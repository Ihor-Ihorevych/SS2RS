//! The player profiles (T10-094): a name and the folders the player's settings and saves live in.
//!
//! The first profile is the player the game had before profiles existed: its settings, bindings and options are the
//! files in the configuration folder and its saves the files in the save folder, exactly where they always were, so
//! an existing player's data is the first profile and nothing is moved or rewritten. Every profile made after it has
//! a folder of its own, `profiles/<folder>` under the configuration folder (settings, options, bindings) and under the
//! save folder (saves). The list of profiles and the one in use are kept in `profiles.toml` of the configuration
//! folder, which is written only once the player makes, renames, deletes or switches a profile.
//!
//! Stand-in: the original keeps its profiles in the install, one folder named by a hash of the name with a signed
//! `Profile.dat`; this port keeps its own settings files and does not write the original's.

use std::path::{Path, PathBuf};

use ss2_ui::profile_screen::{MAX_PROFILES, ProfileProblem, check_name};

/// The index of the profiles, in the configuration folder.
const INDEX_FILE: &str = "profiles.toml";
/// The same as the index, written after it, for when the index cannot be read (T10-198).
const INDEX_BACKUP: &str = "profiles.toml.bak";
/// The folder under the configuration and save folders that holds the profiles after the first.
const FOLDERS: &str = "profiles";
/// What the first profile is called until the player renames it (the first name the original offers).
pub(crate) const FIRST_NAME: &str = "Serious Sam";
/// The longest folder name made from a profile's name.
const FOLDER_CHARS: usize = 24;

/// One profile: its name and the folder under `profiles/` (empty for the first one, which uses the folders themselves).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    name: String,
    folder: String,
}

/// Where a profile's files are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProfilePaths {
    /// The settings file; the options and the bindings sit beside it.
    pub(crate) settings: PathBuf,
    /// The folder of the profile's saves.
    pub(crate) saves: PathBuf,
}

/// The profiles of this player and the one in use.
#[derive(Clone, Debug)]
pub(crate) struct ProfileStore {
    config_dir: PathBuf,
    save_dir: PathBuf,
    entries: Vec<Entry>,
    active: usize,
}

/// A folder name that cannot leave the profiles folder.
fn safe_folder(folder: &str) -> bool {
    !folder.is_empty()
        && folder.len() <= 64
        && folder
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The part of a folder name that comes from the profile's name: lower-case letters and digits, the rest dashes.
fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().take(FOLDER_CHARS) {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

/// The table of the index at `path`, if it is one: it reads and has a list of profiles.
fn read_index(path: &Path) -> Option<toml::Table> {
    let table = std::fs::read_to_string(path)
        .ok()?
        .parse::<toml::Table>()
        .ok()?;
    table
        .get("profile")
        .is_some_and(toml::Value::is_array)
        .then_some(table)
}

/// The number and the rest of a folder that [`ProfileStore::create`] named: `p2-mia` is 2 and `mia`, `p3` is 3 and nothing.
fn numbered(folder: &str) -> Option<(usize, &str)> {
    let (number, rest) = folder
        .strip_prefix('p')?
        .split_once('-')
        .unwrap_or((folder.strip_prefix('p')?, ""));
    Some((number.parse().ok()?, rest))
}

impl ProfileStore {
    /// The profiles of the folders. No index is the single first profile; an entry of it that makes no sense (no name, a
    /// folder that is not a plain name, a repeat) is left out. A damaged or empty one (T10-198) is read from its backup, and what
    /// that does not know is found by its folder.
    pub(crate) fn open(config_dir: &Path, save_dir: &Path) -> Self {
        let first = Entry {
            name: FIRST_NAME.to_string(),
            folder: String::new(),
        };
        let mut store = Self {
            config_dir: config_dir.to_path_buf(),
            save_dir: save_dir.to_path_buf(),
            entries: vec![first.clone()],
            active: 0,
        };
        let index = config_dir.join(INDEX_FILE);
        let read = read_index(&index);
        let damaged = read.is_none() && index.exists();
        let table = if damaged {
            tracing::warn!(path = %index.display(), "the list of profiles cannot be read: looking for them");
            read_index(&config_dir.join(INDEX_BACKUP)).unwrap_or_default()
        } else if let Some(table) = read {
            table
        } else {
            return store;
        };
        let listed = table.get("profile").and_then(toml::Value::as_array);
        let mut entries: Vec<Entry> = Vec::new();
        for item in listed.into_iter().flatten() {
            let text = |key: &str| item.get(key).and_then(toml::Value::as_str).unwrap_or("");
            let (name, folder) = (text("name").trim(), text("folder"));
            let fine = !name.is_empty()
                && (folder.is_empty() || safe_folder(folder))
                && entries.iter().all(|e| e.folder != folder)
                && entries
                    .iter()
                    .all(|e| e.name.to_lowercase() != name.to_lowercase());
            if fine && entries.len() < MAX_PROFILES {
                entries.push(Entry {
                    name: name.to_string(),
                    folder: folder.to_string(),
                });
            }
        }
        // The first profile is the one whose folder is the folders themselves; it is always there.
        match entries.iter().position(|e| e.folder.is_empty()) {
            Some(i) => entries.swap(0, i),
            None => entries.insert(0, first),
        }
        if damaged {
            store.adopt_folders(&mut entries);
        }
        entries.truncate(MAX_PROFILES);
        let active = table
            .get("active")
            .and_then(toml::Value::as_integer)
            .and_then(|i| usize::try_from(i).ok())
            .filter(|i| *i < entries.len())
            .unwrap_or(0);
        store.entries = entries;
        store.active = active;
        store
    }

    /// Add the profiles whose folders are there and which `entries` does not name, in the order they were made. The name of one is what
    /// its folder's name has of it.
    fn adopt_folders(&self, entries: &mut Vec<Entry>) {
        let mut found: Vec<(usize, String)> = std::fs::read_dir(self.config_dir.join(FOLDERS))
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter(|e| e.path().is_dir())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|folder| safe_folder(folder) && entries.iter().all(|e| e.folder != *folder))
            .filter_map(|folder| Some((numbered(&folder)?.0, folder)))
            .collect();
        found.sort();
        for (number, folder) in found {
            let rest = numbered(&folder).map_or("", |(_, rest)| rest);
            let names: Vec<String> = entries.iter().map(|e| e.name.clone()).collect();
            let name = [
                rest.replace('-', " "),
                format!("Profile {number}"),
                folder.clone(),
            ]
            .into_iter()
            .find_map(|name| check_name(&name, &names, None).ok());
            if let Some(name) = name {
                entries.push(Entry { name, folder });
            }
        }
    }

    /// The names, first profile first.
    pub(crate) fn names(&self) -> Vec<String> {
        self.entries.iter().map(|e| e.name.clone()).collect()
    }

    /// The profile in use.
    pub(crate) fn active(&self) -> usize {
        self.active
    }

    /// Where profile `index`'s files are.
    pub(crate) fn paths(&self, index: usize) -> ProfilePaths {
        let folder = self.entries.get(index).map_or("", |e| e.folder.as_str());
        if folder.is_empty() {
            ProfilePaths {
                settings: self.config_dir.join("settings.toml"),
                saves: self.save_dir.clone(),
            }
        } else {
            ProfilePaths {
                settings: self
                    .config_dir
                    .join(FOLDERS)
                    .join(folder)
                    .join("settings.toml"),
                saves: self.save_dir.join(FOLDERS).join(folder),
            }
        }
    }

    /// Make a profile named `name`; its index.
    ///
    /// # Errors
    /// The name is empty or taken, there are too many profiles, or the folders or the index cannot be written.
    pub(crate) fn create(&mut self, name: &str) -> Result<usize, ProfileProblem> {
        let name = check_name(name, &self.names(), None)?;
        if self.entries.len() >= MAX_PROFILES {
            return Err(ProfileProblem::TooMany);
        }
        let number = self.entries.len() + 1;
        let mut folder = format!("p{number}-{}", slug(&name));
        let folder = loop {
            let trimmed = folder.trim_end_matches('-').to_string();
            if self.entries.iter().all(|e| e.folder != trimmed)
                && !self.config_dir.join(FOLDERS).join(&trimmed).exists()
            {
                break trimmed;
            }
            folder = format!("{trimmed}-x");
        };
        self.entries.push(Entry {
            name,
            folder: folder.clone(),
        });
        let made = std::fs::create_dir_all(self.config_dir.join(FOLDERS).join(&folder))
            .and_then(|()| std::fs::create_dir_all(self.save_dir.join(FOLDERS).join(&folder)))
            .map_err(|e| tracing::warn!("cannot make the folders of profile {folder}: {e}"))
            .is_ok()
            && self.write();
        if made {
            Ok(self.entries.len() - 1)
        } else {
            self.entries.pop();
            Err(ProfileProblem::Failed)
        }
    }

    /// Give profile `index` the name `name`.
    ///
    /// # Errors
    /// The name is empty or taken, or the index cannot be written.
    pub(crate) fn rename(&mut self, index: usize, name: &str) -> Result<(), ProfileProblem> {
        let name = check_name(name, &self.names(), Some(index))?;
        let Some(entry) = self.entries.get_mut(index) else {
            return Err(ProfileProblem::Failed);
        };
        let old = std::mem::replace(&mut entry.name, name);
        if self.write() {
            Ok(())
        } else {
            self.entries[index].name = old;
            Err(ProfileProblem::Failed)
        }
    }

    /// Delete profile `index` with its settings and saves. The first profile cannot be deleted: its files are the
    /// ones the game had before profiles.
    ///
    /// # Errors
    /// [`ProfileProblem::Kept`] for the first profile; [`ProfileProblem::Failed`] when the folders cannot be removed
    /// or the index written.
    pub(crate) fn delete(&mut self, index: usize) -> Result<(), ProfileProblem> {
        let Some(entry) = self.entries.get(index) else {
            return Err(ProfileProblem::Failed);
        };
        if entry.folder.is_empty() {
            return Err(ProfileProblem::Kept);
        }
        // The saves first: a file in use is likelier there, and the profile that stays keeps its settings then.
        for dir in [&self.save_dir, &self.config_dir] {
            match std::fs::remove_dir_all(dir.join(FOLDERS).join(&entry.folder)) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    tracing::warn!("cannot delete {}: {e}", dir.display());
                    return Err(ProfileProblem::Failed);
                }
            }
        }
        self.entries.remove(index);
        if self.active == index {
            self.active = 0;
        } else if self.active > index {
            self.active -= 1;
        }
        if self.write() {
            Ok(())
        } else {
            Err(ProfileProblem::Failed)
        }
    }

    /// Use profile `index` from now on (also at the next start).
    pub(crate) fn set_active(&mut self, index: usize) {
        if index < self.entries.len() && index != self.active {
            self.active = index;
            self.write();
        }
    }

    /// Write the index (to a temporary file first, then renamed, so a crash cannot leave half of it).
    fn write(&self) -> bool {
        let profiles: Vec<toml::Value> = self
            .entries
            .iter()
            .map(|e| {
                let mut t = toml::Table::new();
                t.insert("name".into(), toml::Value::String(e.name.clone()));
                t.insert("folder".into(), toml::Value::String(e.folder.clone()));
                toml::Value::Table(t)
            })
            .collect();
        let mut table = toml::Table::new();
        table.insert("active".into(), toml::Value::Integer(self.active as i64));
        table.insert("profile".into(), toml::Value::Array(profiles));
        let Ok(text) = toml::to_string_pretty(&table) else {
            return false;
        };
        let path = self.config_dir.join(INDEX_FILE);
        let written = crate::write_trouble::write_replacing(&path, text.as_bytes());
        let ok = written.is_ok();
        // After it, so that one of the two is whole at any moment.
        if ok
            && let Err(e) = crate::write_trouble::write_replacing(
                &self.config_dir.join(INDEX_BACKUP),
                text.as_bytes(),
            )
        {
            tracing::warn!("no backup of the list of profiles: {e}");
        }
        crate::write_trouble::report(crate::write_trouble::Kind::Profiles, &path, written);
        ok
    }
}

#[cfg(test)]
#[path = "profiles_tests.rs"]
mod tests;
