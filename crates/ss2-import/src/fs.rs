//! The plain-folder side: a folder on the disk as a source (the desktop test path, a card the app can read directly) and
//! the game data folder as the destination.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use crate::error::ImportError;
use crate::tree::{DestTree, SourceEntry, SourceTree};

/// A folder on the disk as a [`SourceTree`]. Ids are slash separated paths below the root (the root is `""`).
pub struct FsSource {
    root: PathBuf,
}

impl FsSource {
    /// The folder `root`.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn path(&self, id: &str) -> PathBuf {
        let mut path = self.root.clone();
        for part in id
            .split('/')
            .filter(|p| !p.is_empty() && *p != "." && *p != "..")
        {
            path.push(part);
        }
        path
    }
}

impl SourceTree for FsSource {
    fn root(&self) -> String {
        String::new()
    }

    fn label(&self) -> String {
        self.root.file_name().map_or_else(
            || self.root.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        )
    }

    fn list(&self, dir: &str) -> Result<Vec<SourceEntry>, ImportError> {
        let path = self.path(dir);
        let unreadable = |e: io::Error| ImportError::Unreadable {
            what: path.display().to_string(),
            reason: e.to_string(),
        };
        let mut out = Vec::new();
        for entry in fs::read_dir(&path).map_err(unreadable)? {
            let entry = entry.map_err(unreadable)?;
            let meta = entry.metadata().map_err(unreadable)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let id = if dir.is_empty() {
                name.clone()
            } else {
                format!("{dir}/{name}")
            };
            out.push(SourceEntry {
                id,
                name,
                is_dir: meta.is_dir(),
                size: meta.is_file().then_some(meta.len()),
            });
        }
        Ok(out)
    }

    fn open(&self, id: &str) -> Result<Box<dyn Read + Send>, ImportError> {
        let path = self.path(id);
        File::open(&path)
            .map(|f| Box::new(f) as Box<dyn Read + Send>)
            .map_err(|e| ImportError::Source {
                file: path
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
                reason: e.to_string(),
            })
    }
}

/// The game data folder as a [`DestTree`]: files are written as `<name>.part` and renamed when whole.
pub struct FsDest {
    dir: PathBuf,
    free: Option<FreeSpace>,
}

/// Answers how many bytes are free where the copy goes.
pub type FreeSpace = Box<dyn Fn() -> Option<u64> + Send + Sync>;

/// The suffix of an unfinished file.
pub const PART_SUFFIX: &str = ".part";

impl FsDest {
    /// The folder `dir` (made when the first file is created).
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            free: None,
        }
    }

    /// Ask `free` for the free space (the platform knows; the standard library does not).
    #[must_use]
    pub fn with_free_space(mut self, free: FreeSpace) -> Self {
        self.free = Some(free);
        self
    }

    /// The folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn part(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}{PART_SUFFIX}"))
    }
}

impl DestTree for FsDest {
    fn len(&self, name: &str) -> Option<u64> {
        fs::metadata(self.dir.join(name))
            .ok()
            .filter(fs::Metadata::is_file)
            .map(|m| m.len())
    }

    fn create(&self, name: &str) -> io::Result<Box<dyn Write + Send>> {
        fs::create_dir_all(&self.dir)?;
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(self.part(name))?;
        Ok(Box::new(BufWriter::with_capacity(1 << 20, file)))
    }

    fn commit(&self, name: &str) -> io::Result<()> {
        let part = self.part(name);
        OpenOptions::new().write(true).open(&part)?.sync_all()?;
        let target = self.dir.join(name);
        // Windows does not rename over an existing file the way other systems do.
        if target.exists() {
            fs::remove_file(&target)?;
        }
        fs::rename(part, target)
    }

    fn abandon(&self, name: &str) {
        let _ = fs::remove_file(self.part(name));
    }

    fn free_space(&self) -> Option<u64> {
        self.free.as_ref().and_then(|f| f())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::copy::copy_all;
    use crate::fake::pattern;
    use crate::plan::plan;
    use crate::progress::{Cancel, Progress};

    fn write(dir: &Path, rel: &str, content: &[u8]) {
        let path = dir.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    #[test]
    fn a_folder_on_the_disk_is_copied_and_the_partial_file_is_gone() {
        let from = tempfile::tempdir().unwrap();
        let to = tempfile::tempdir().unwrap();
        write(
            from.path(),
            "Sam/All_PC_01.gro",
            &pattern("All_PC_01.gro", 3_000_000),
        );
        write(from.path(), "Sam/Patch_02_068.gro", b"patch");
        write(from.path(), "Sam/Bin/Engine.dll", b"dll");
        let source = FsSource::new(from.path());
        let dest = FsDest::new(to.path().join("game-data"));
        let p = plan(&source).unwrap();
        assert_eq!(p.root_name, "Sam");
        let report = copy_all(&source, &dest, &p, &Progress::new(), &Cancel::default()).unwrap();
        assert_eq!(report.copied, 2);
        let out = to.path().join("game-data");
        assert_eq!(
            fs::read(out.join("All_PC_01.gro")).unwrap(),
            pattern("All_PC_01.gro", 3_000_000)
        );
        assert_eq!(fs::read(out.join("Patch_02_068.gro")).unwrap(), b"patch");
        let mut names: Vec<String> = fs::read_dir(&out)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["All_PC_01.gro", "Patch_02_068.gro"]);
        // The second run finds both files finished.
        let again = copy_all(&source, &dest, &p, &Progress::new(), &Cancel::default()).unwrap();
        assert_eq!((again.copied, again.resumed), (0, 2));
    }

    #[test]
    fn a_finished_file_of_another_size_is_replaced() {
        let from = tempfile::tempdir().unwrap();
        let to = tempfile::tempdir().unwrap();
        write(from.path(), "All_PC_01.gro", b"new content");
        write(to.path(), "All_PC_01.gro", b"old");
        write(to.path(), "All_PC_01.gro.part", b"half");
        let source = FsSource::new(from.path());
        let dest = FsDest::new(to.path());
        let p = plan(&source).unwrap();
        copy_all(&source, &dest, &p, &Progress::new(), &Cancel::default()).unwrap();
        assert_eq!(
            fs::read(to.path().join("All_PC_01.gro")).unwrap(),
            b"new content"
        );
        assert!(!to.path().join("All_PC_01.gro.part").exists());
    }

    #[test]
    fn listing_a_missing_folder_is_an_error_not_a_panic() {
        let source = FsSource::new("Z:/definitely/not/here");
        assert!(matches!(
            source.list(""),
            Err(ImportError::Unreadable { .. })
        ));
    }

    #[test]
    fn ids_cannot_climb_out_of_the_root() {
        let source = FsSource::new("root");
        assert_eq!(
            source.path("a/../../b"),
            Path::new("root").join("a").join("b")
        );
    }
}
