//! Writing a small file whole or not at all (T10-198), and not losing one that cannot be read (T10-208).

use std::cell::Cell;
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How often what another program may be in the way of is tried, and how long is waited between (chosen): a virus scanner or a
/// folder that is copied to a cloud holds a file for moments, often just after it was written.
const TRIES: usize = 4;
const BETWEEN: Duration = Duration::from_millis(25);

thread_local! {
    static SET_ASIDE: Cell<bool> = const { Cell::new(false) };
}

/// Do `what`, again after a moment while the system refuses it. A thing that is not there is not waited for.
fn patiently<T>(mut what: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    for _ in 1..TRIES {
        match what() {
            Err(e) if !matches!(e.kind(), ErrorKind::NotFound | ErrorKind::StorageFull) => {
                std::thread::sleep(BETWEEN);
            }
            done => return done,
        }
    }
    what()
}

/// [`std::fs::rename`], again after a moment while another program holds one of the files.
///
/// # Errors
/// Those of the last try.
pub fn rename_patiently(from: &Path, to: &Path) -> std::io::Result<()> {
    patiently(|| std::fs::rename(from, to))
}

/// The small file at `path`, one that is written again as a whole later. `None` without one, and for one that cannot be read, which
/// is [`set_aside`].
pub fn read_or_set_aside(path: &Path) -> Option<Vec<u8>> {
    match patiently(|| std::fs::read(path)) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => {
            set_aside(path, &e);
            None
        }
    }
}

/// Where [`set_aside`] puts the file `path`.
#[must_use]
pub fn aside(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".damaged");
    path.with_file_name(name)
}

/// The file at `path` is not understood, for the reason `why`: give it another name, so that the next write, which knows nothing of
/// what was in it, does not replace it. [`was_set_aside`] tells of it.
pub fn set_aside(path: &Path, why: &dyn std::fmt::Display) {
    if path.is_dir() {
        return;
    }
    let kept = aside(path);
    match rename_patiently(path, &kept) {
        Ok(()) => {
            tracing::warn!(
                "{} cannot be used: {why}; it is kept as {}",
                path.display(),
                kept.display()
            );
            SET_ASIDE.with(|told| told.set(true));
        }
        Err(e) => tracing::warn!("{} cannot be used: {why}; nor renamed: {e}", path.display()),
    }
}

/// Whether this thread has [`set_aside`] a file since it was last asked.
pub fn was_set_aside() -> bool {
    SET_ASIDE.with(|told| told.replace(false))
}

/// The file `path` is written beside before it takes the place of the old one.
#[must_use]
pub fn sibling(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    path.with_file_name(name)
}

/// Write `bytes` as the file `path`, whole or not at all: to a sibling first, then renamed over the old file. Folders on the way are
/// made. The sibling is on the disk before it is renamed: a file system may keep the new name and lose the contents when the power
/// goes, which leaves an empty file.
///
/// # Errors
/// A full disk, a read-only folder, a file another program holds: what was at `path` is untouched then and no half file is left.
pub fn replace_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = sibling(path);
    let written = std::fs::File::create(&tmp).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    let done = written.and_then(|()| rename_patiently(&tmp, path));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_replaced_whole_and_a_failure_leaves_the_old_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a/b/settings.toml");
        replace_file(&path, b"one").unwrap();
        replace_file(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        // A folder stands where the file should go.
        let taken = dir.path().join("a/b/taken");
        std::fs::create_dir_all(taken.join("full")).unwrap();
        assert!(replace_file(&taken, b"three").is_err());
        let mut left: Vec<_> = std::fs::read_dir(dir.path().join("a/b"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["settings.toml", "taken"]);
    }

    #[test]
    fn a_file_that_cannot_be_used_is_kept_under_another_name_and_told_of_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        assert_eq!(read_or_set_aside(&path), None);
        assert!(!was_set_aside(), "there was none");
        std::fs::write(&path, "one").unwrap();
        assert_eq!(read_or_set_aside(&path).unwrap(), b"one");
        set_aside(&path, &"broken");
        assert!(was_set_aside() && !was_set_aside());
        replace_file(&path, b"two").unwrap();
        assert_eq!(std::fs::read(aside(&path)).unwrap(), b"one");
        // A folder in the file's place is not the player's settings.
        std::fs::create_dir(dir.path().join("folder")).unwrap();
        assert_eq!(read_or_set_aside(&dir.path().join("folder")), None);
        assert!(dir.path().join("folder").is_dir() && !was_set_aside());
    }

    #[test]
    fn what_is_refused_for_a_moment_is_tried_again() {
        let refused = || std::io::Error::from(ErrorKind::PermissionDenied);
        let mut left = 2;
        let done = patiently(|| {
            left -= 1;
            if left > 0 { Err(refused()) } else { Ok(()) }
        });
        assert!(done.is_ok());
        let mut tries = 0;
        let never = patiently(|| -> std::io::Result<()> {
            tries += 1;
            Err(refused())
        });
        assert!(never.is_err() && tries == TRIES);
        tries = 0;
        let none = patiently(|| -> std::io::Result<()> {
            tries += 1;
            Err(ErrorKind::NotFound.into())
        });
        assert!(none.is_err() && tries == 1);
    }
}
