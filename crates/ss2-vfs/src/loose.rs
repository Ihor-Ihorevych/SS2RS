//! The loose files of an install's `Content` folder, for a developer who edits them while the game runs (T02-011b).
//!
//! [`LooseContent`] is a layer to mount over the archives: it serves `content/...` from the install folder, so a file
//! saved there is what the next read gets, and [`changes`](LooseContent::changes) says which files were added,
//! changed or removed. It is for a developer mode: the game itself does not mount it.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::UNIX_EPOCH;

use ss2_core::hotreload::{FileStamp, FileWatcher};
use ss2_core::{Error, Result};

use crate::{DirEntry, DirectoryVfs, EntryKind, ReadSeek, Stat, Vfs, VfsPath};

/// The folder of the install that is served and watched.
const CONTENT: &str = "content";
/// Folders nested deeper than this are not watched.
const MAX_DEPTH: usize = 16;

/// The loose `content/...` files of an install; clones share what [`changes`](Self::changes) has seen.
#[derive(Clone, Debug)]
pub struct LooseContent {
    files: Arc<DirectoryVfs>,
    root: PathBuf,
    watcher: Arc<Mutex<FileWatcher>>,
}

impl LooseContent {
    /// The loose files of the install in `dir`, as they are now: what is there already is not a change.
    ///
    /// # Errors
    /// As [`DirectoryVfs::new`].
    pub fn new(dir: impl AsRef<Path>) -> Result<Self> {
        let root = dir.as_ref().to_path_buf();
        let loose = Self {
            files: Arc::new(DirectoryVfs::new(&root)?),
            root,
            // A file is reported when it has looked the same twice: an editor may still be writing it.
            watcher: Arc::new(Mutex::new(FileWatcher::new(1))),
        };
        let now = loose.scan();
        loose.lock().baseline(&now);
        Ok(loose)
    }

    /// The files added, changed (by length or time of writing) and removed, in path order, each once, on the
    /// second call that finds it so. Archives are not watched.
    pub fn changes(&self) -> Vec<VfsPath> {
        let now = self.scan();
        self.lock()
            .poll(&now)
            .into_iter()
            .filter_map(|c| VfsPath::new(&c.path).ok())
            .collect()
    }

    fn lock(&self) -> MutexGuard<'_, FileWatcher> {
        self.watcher.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn scan(&self) -> Vec<(String, FileStamp)> {
        let mut now = Vec::new();
        if let Ok(entries) = fs::read_dir(&self.root) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if name
                    .to_str()
                    .is_some_and(|n| n.eq_ignore_ascii_case(CONTENT))
                {
                    walk(&entry.path(), CONTENT, 0, &mut now);
                }
            }
        }
        now
    }

    fn check(path: &VfsPath) -> Result<()> {
        if path.is_root() || path.as_str().split('/').next() == Some(CONTENT) {
            Ok(())
        } else {
            Err(Error::NotFound(path.to_string()))
        }
    }
}

fn walk(dir: &Path, prefix: &str, depth: usize, out: &mut Vec<(String, FileStamp)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        // Not following links: what `DirectoryVfs` does not serve is not watched.
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        let path = format!("{prefix}/{name}");
        if meta.is_dir() && depth < MAX_DEPTH {
            walk(&entry.path(), &path, depth + 1, out);
        } else if meta.is_file()
            && !name.to_ascii_lowercase().ends_with(".gro")
            && let Ok(path) = VfsPath::new(&path)
        {
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
            let stamp = FileStamp {
                modified,
                size: meta.len(),
            };
            out.push((path.as_str().to_owned(), stamp));
        }
    }
}

impl Vfs for LooseContent {
    fn stat(&self, path: &VfsPath) -> Result<Stat> {
        Self::check(path)?;
        self.files.stat(path)
    }

    fn open(&self, path: &VfsPath) -> Result<Box<dyn ReadSeek>> {
        Self::check(path)?;
        self.files.open(path)
    }

    fn list(&self, dir: &VfsPath) -> Result<Vec<DirEntry>> {
        Self::check(dir)?;
        let mut entries = self.files.list(dir)?;
        if dir.is_root() {
            entries.retain(|e| e.name == CONTENT && e.kind == EntryKind::Dir);
        }
        Ok(entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LayeredVfs, MemoryVfs};

    fn path(p: &str) -> VfsPath {
        VfsPath::new(p).unwrap()
    }

    fn write(dir: &Path, name: &str, text: &str) {
        let file = dir.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    #[test]
    fn only_content_is_served_over_the_layers_below() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "Content/A/x.ep", "loose");
        write(dir.path(), "Bin/y.txt", "not served");
        let mut vfs = LayeredVfs::new();
        vfs.mount(
            "base",
            MemoryVfs::from_files([("content/a/x.ep", &b"packed"[..])]).unwrap(),
        );
        vfs.mount("loose", LooseContent::new(dir.path()).unwrap());
        assert_eq!(vfs.read(&path("Content/A/x.ep")).unwrap(), b"loose");
        assert!(!vfs.exists(&path("bin/y.txt")));
        assert_eq!(vfs.list(&VfsPath::root()).unwrap().len(), 1);
    }

    #[test]
    fn added_changed_and_removed_files_are_reported_once() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "Content/A/old.ep", "1");
        let loose = LooseContent::new(dir.path()).unwrap();
        assert_eq!(loose.changes(), [], "what was there is not a change");

        // A change is reported by the second look that finds the file the same.
        let settled = |loose: &LooseContent| {
            assert_eq!(loose.changes(), [], "it may still be being written");
            loose.changes()
        };
        write(dir.path(), "Content/A/new.wav", "n");
        write(dir.path(), "Content/A/pack.gro", "not watched");
        write(dir.path(), "outside.txt", "not watched");
        assert_eq!(settled(&loose), [path("content/a/new.wav")]);
        assert_eq!(loose.changes(), []);

        write(dir.path(), "Content/A/old.ep", "22");
        assert_eq!(settled(&loose.clone()), [path("content/a/old.ep")]);
        assert_eq!(loose.changes(), [], "clones share what was seen");

        fs::remove_file(dir.path().join("Content/A/new.wav")).unwrap();
        assert_eq!(settled(&loose), [path("content/a/new.wav")]);
    }
}
