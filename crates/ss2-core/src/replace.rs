//! Writing a small file whole or not at all (T10-198).

use std::io::Write as _;
use std::path::{Path, PathBuf};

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
    let done = written.and_then(|()| std::fs::rename(&tmp, path));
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
}
