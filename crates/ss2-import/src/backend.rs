//! The platform's half: how the player picks a folder, and where the copy goes.
//!
//! On Android the backend (registered by `ss2-android`) shows the system's folder picker and hands back the document
//! tree the player chose. On a PC there is none, except the test path: with `SS2_IMPORT_FROM=<folder>` the "pick" answers
//! at once with that folder, so the whole import screen can be tried and rendered without a phone.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use crate::fs::FsSource;
use crate::tree::SourceTree;

/// The environment variable that makes a PC "pick" a plain folder (a test path).
pub const ENV_FROM: &str = "SS2_IMPORT_FROM";
/// The environment variable that names the destination folder on a PC (default: `game-data` in the data folder).
pub const ENV_TO: &str = "SS2_IMPORT_TO";

/// What a picker answers while the player chooses.
pub enum PickState {
    /// No picker was started.
    Idle,
    /// The player is choosing.
    Waiting,
    /// A folder was chosen.
    Picked(Arc<dyn SourceTree>),
    /// The player left the picker without choosing.
    Cancelled,
    /// The picker could not be shown or answered with something unusable.
    Failed(String),
}

/// A way to choose a folder to import from.
pub trait Backend: Send + Sync {
    /// Show the picker. Returns at once; the answer comes through [`Backend::poll_pick`]. Starting a pick drops the
    /// answer of an earlier one that nobody collected (the player left the screen before the picker closed).
    ///
    /// # Errors
    /// Why the picker could not be shown.
    fn start_pick(&self) -> Result<(), String>;

    /// The picker's state. A finished answer (`Picked`, `Cancelled`, `Failed`) is given once; then it reads `Idle`.
    fn poll_pick(&self) -> PickState;

    /// The folder the player picked on an earlier run and the system still lets the app read, if any.
    fn remembered(&self) -> Option<Arc<dyn SourceTree>>;

    /// Free bytes at `dir`, when the platform can say.
    fn free_space(&self, dir: &Path) -> Option<u64>;

    /// Whether the app may read the folders of the main storage ("all files access" on Android, T03-080): `None` where
    /// there is no such permission to ask for (a PC, Android 10), `Some(false)` before the player allowed it.
    fn all_files_access(&self) -> Option<bool> {
        None
    }

    /// Open the system's settings page where the player allows the app to read all files. Returns at once;
    /// [`Backend::all_files_access`] turns `true` when the player came back with it allowed.
    ///
    /// # Errors
    /// Why the page could not be opened.
    fn request_all_files_access(&self) -> Result<(), String> {
        Err("this device has no such permission to ask for".into())
    }
}

static BACKEND: OnceLock<Arc<dyn Backend>> = OnceLock::new();
static DESTINATION: OnceLock<PathBuf> = OnceLock::new();

/// Register the platform's backend (once, at start-up; later calls are ignored).
pub fn set_backend(backend: Arc<dyn Backend>) {
    let _ = BACKEND.set(backend);
}

/// Name the folder the import copies into (once; later calls are ignored).
pub fn set_destination(dir: PathBuf) {
    let _ = DESTINATION.set(dir);
}

/// A "picker" that answers with a plain folder at once. The PC test path (`SS2_IMPORT_FROM`).
pub struct FolderBackend {
    folder: PathBuf,
    state: Mutex<PickState>,
}

impl FolderBackend {
    /// A backend that picks `folder`.
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
            state: Mutex::new(PickState::Idle),
        }
    }
}

impl Backend for FolderBackend {
    fn start_pick(&self) -> Result<(), String> {
        if !self.folder.is_dir() {
            return Err(format!("{} is not a folder", self.folder.display()));
        }
        if let Ok(mut s) = self.state.lock() {
            *s = PickState::Picked(Arc::new(FsSource::new(self.folder.clone())));
        }
        Ok(())
    }

    fn poll_pick(&self) -> PickState {
        self.state.lock().map_or(PickState::Idle, |mut s| {
            std::mem::replace(&mut *s, PickState::Idle)
        })
    }

    fn remembered(&self) -> Option<Arc<dyn SourceTree>> {
        None
    }

    fn free_space(&self, _dir: &Path) -> Option<u64> {
        None
    }
}

/// How the import is set up on this run.
#[derive(Clone)]
pub struct Setup {
    /// The picker.
    pub backend: Arc<dyn Backend>,
    /// The folder the copy goes into.
    pub dest: PathBuf,
}

/// The import set-up of this run, or `None` when the import does not apply (an ordinary PC run). It applies when a
/// platform registered a backend (Android) or `SS2_IMPORT_FROM` names a folder. The destination is the registered one,
/// else `SS2_IMPORT_TO`, else `default_dest()` (the app's data folder plus `game-data`); `None` without any.
pub fn setup(
    var: impl Fn(&str) -> Option<String>,
    default_dest: impl FnOnce() -> Option<PathBuf>,
) -> Option<Setup> {
    let backend: Arc<dyn Backend> = match BACKEND.get() {
        Some(b) => b.clone(),
        None => {
            let from = var(ENV_FROM).filter(|v| !v.trim().is_empty())?;
            Arc::new(FolderBackend::new(from.trim()))
        }
    };
    let dest = DESTINATION
        .get()
        .cloned()
        .or_else(|| {
            var(ENV_TO)
                .filter(|v| !v.trim().is_empty())
                .map(|v| PathBuf::from(v.trim()))
        })
        .or_else(default_dest)?;
    Some(Setup { backend, dest })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_backend_answers_once() {
        let dir = tempfile::tempdir().unwrap();
        let b = FolderBackend::new(dir.path());
        assert!(matches!(b.poll_pick(), PickState::Idle));
        b.start_pick().unwrap();
        assert!(matches!(b.poll_pick(), PickState::Picked(_)));
        assert!(matches!(b.poll_pick(), PickState::Idle));
    }

    #[test]
    fn a_missing_folder_cannot_be_picked() {
        let b = FolderBackend::new("Z:/not/here");
        assert!(b.start_pick().is_err());
        assert!(matches!(b.poll_pick(), PickState::Idle));
    }

    #[test]
    fn the_test_path_needs_its_variable_and_a_destination() {
        let none = |_: &str| None;
        assert!(setup(none, || Some("d".into())).is_none());
        let from_only = |k: &str| (k == ENV_FROM).then(|| "src".to_string());
        assert!(setup(from_only, || None).is_none());
        let s = setup(from_only, || Some("data".into())).unwrap();
        assert_eq!(s.dest, PathBuf::from("data"));
        let both = |k: &str| match k {
            ENV_FROM => Some(" src ".to_string()),
            ENV_TO => Some("out".to_string()),
            _ => None,
        };
        assert_eq!(
            setup(both, || Some("data".into())).unwrap().dest,
            PathBuf::from("out")
        );
        let blank = |k: &str| (k == ENV_FROM).then(|| "  ".to_string());
        assert!(setup(blank, || Some("d".into())).is_none());
    }
}
