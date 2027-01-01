//! The plain-folder side: a folder on the disk as a source (the desktop test path, a card the app can read directly) and
//! the game data folder as the destination.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::error::ImportError;
use crate::plan::safe_path;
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

    fn open_at(&self, id: &str, offset: u64) -> Result<Box<dyn Read + Send>, ImportError> {
        let path = self.path(id);
        read_from(&path, offset).map_err(|e| ImportError::Source {
            file: path
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
            reason: e.to_string(),
        })
    }
}

/// The file `path` from the byte `offset` on.
fn read_from(path: &Path, offset: u64) -> io::Result<Box<dyn Read + Send>> {
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(offset))?;
    Ok(Box::new(file))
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

/// The name of the small file that says a copy was begun in a folder and is not known to be whole (T03-141). The copy writes it
/// before the first file it creates; the app removes it ([`FsDest::finish`]) when the copy is whole and passed the install check.
/// A folder without it and without an unfinished piece is taken as complete, which is what a copy of 0.1.0 and 0.1.1 is.
pub const UNFINISHED_MARKER: &str = ".ss2rs-copy-unfinished";

/// The marker a copy writes instead of [`UNFINISHED_MARKER`] when the folder held a whole copy already (T03-164): files are
/// replaced one by one, each when it is whole, so the game can be played whenever the import stops.
pub const UPDATE_MARKER: &str = ".ss2rs-update-unfinished";

/// Whether the game-data folder `dir` holds a copy that was begun and not finished, so that there is no game to play in it yet:
/// the marker, or a piece an earlier try left. Not a whole copy into which another import was begun ([`UPDATE_MARKER`]).
pub fn copy_unfinished(dir: &Path) -> bool {
    dir.join(UNFINISHED_MARKER).is_file() || (!dir.join(UPDATE_MARKER).is_file() && has_piece(dir))
}

/// Whether an earlier try left a piece of a file directly in `dir`.
fn has_piece(dir: &Path) -> bool {
    any_name(dir, |name| name.ends_with(PART_SUFFIX))
}

fn any_name(dir: &Path, wanted: impl Fn(&str) -> bool) -> bool {
    fs::read_dir(dir).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|e| wanted(&e.file_name().to_string_lossy()))
    })
}

/// How many bytes are written at most before the storage is asked to really have them (T03-060). What a device that lost
/// its power had not stored yet can be missing or empty in a piece that has its full length; the next try compares more
/// than this much of the piece's end with the source ([`crate::copy::CHECKED_TAIL`]).
pub const SYNC_EVERY: u64 = 32 << 20;

// The piece's end that is compared holds all that can be missing: what was not stored yet, and the write that crossed it.
const _: () = assert!(crate::copy::CHECKED_TAIL >= SYNC_EVERY + 2 * crate::copy::CHUNK as u64);

/// Writes an unfinished file, storing it every [`SYNC_EVERY`] bytes.
struct PartWriter {
    out: BufWriter<File>,
    unsynced: u64,
}

impl PartWriter {
    fn boxed(file: File) -> Box<dyn Write + Send> {
        Box::new(Self {
            out: BufWriter::with_capacity(1 << 20, file),
            unsynced: 0,
        })
    }
}

impl Write for PartWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.out.write(buf)?;
        self.unsynced += n as u64;
        if self.unsynced >= SYNC_EVERY {
            self.out.flush()?;
            self.out.get_ref().sync_data()?;
            self.unsynced = 0;
        }
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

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

    /// Whether an earlier try left something to go on with: a copy it had not finished ([`copy_unfinished`]), or an import into
    /// a whole copy ([`UPDATE_MARKER`]), beside which the game can be played.
    pub fn has_unfinished(&self) -> bool {
        self.dir.join(UPDATE_MARKER).is_file() || copy_unfinished(&self.dir)
    }

    /// Say that a copy is under way here (the marker, [`UNFINISHED_MARKER`], or [`UPDATE_MARKER`] in a folder that holds a
    /// whole copy); written once.
    fn mark_started(&self) -> io::Result<()> {
        if self.dir.join(UNFINISHED_MARKER).is_file() || self.dir.join(UPDATE_MARKER).is_file() {
            return Ok(());
        }
        let whole = !has_piece(&self.dir)
            && any_name(&self.dir, |name| {
                name.to_ascii_lowercase().ends_with(".gro")
            });
        if whole {
            return fs::write(
                self.dir.join(UPDATE_MARKER),
                b"Another import into this copy of the game's files was begun and has not been checked yet.\n",
            );
        }
        self.mark_unfinished()
    }

    fn mark_unfinished(&self) -> io::Result<()> {
        fs::write(
            self.dir.join(UNFINISHED_MARKER),
            b"A copy of the game's files into this folder was begun and has not been checked yet.\n",
        )
    }

    /// The copy is whole and passed the install check: remove the markers, and the pieces of archives that are still there.
    /// What this copy needed is whole and has its name, so a piece is of an earlier try from another source (T03-171): nobody
    /// goes on with it, and it alone would make the folder an unfinished copy at every start. No marker is not an error.
    ///
    /// # Errors
    /// The error of the removal, when a marker or a piece is there and cannot be removed.
    pub fn finish(&self) -> io::Result<()> {
        for entry in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            let piece = name
                .strip_suffix(PART_SUFFIX)
                .is_some_and(|whole| whole.ends_with(".gro"));
            if piece && entry.file_type().is_ok_and(|t| t.is_file()) {
                fs::remove_file(entry.path())?;
            }
        }
        for marker in [UNFINISHED_MARKER, UPDATE_MARKER] {
            match fs::remove_file(self.dir.join(marker)) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }

    /// Remove the finished archives of this folder that the install check found damaged, and their pieces, so that the next
    /// copy writes them again (a finished file of the right size is otherwise skipped). Only a plain `.gro` file name lying
    /// directly in this folder is touched (no path, no link); returns the names removed.
    pub fn remove_damaged(&self, names: &[String]) -> Vec<String> {
        let mut removed = Vec::new();
        for name in names {
            let plain = !name.is_empty()
                && !name.contains(['/', '\\', ':'])
                && name != "."
                && name != ".."
                && Path::new(name)
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("gro"));
            if !plain {
                continue;
            }
            let path = self.dir.join(name);
            let is_file = fs::symlink_metadata(&path).is_ok_and(|m| m.is_file());
            if is_file && fs::remove_file(&path).is_ok() {
                removed.push(name.clone());
            }
            let _ = fs::remove_file(self.part(name));
        }
        if !removed.is_empty() {
            // T03-164: what was whole is not any more, so the next start goes on with the copy.
            let _ = self.mark_unfinished();
        }
        removed
    }

    fn part(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}{PART_SUFFIX}"))
    }

    /// The file `name` below the folder: a plain file name, or (T10-197) a `/` path of plain names for a loose language file.
    /// A name that could leave the folder is no file of it.
    fn target(&self, name: &str) -> io::Result<PathBuf> {
        if safe_path(name) {
            Ok(self.dir.join(name))
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{name:?} is not a name below the game-data folder"),
            ))
        }
    }

    /// Make the folders `name` lies in.
    fn make_parents(&self, name: &str) -> io::Result<()> {
        match self.target(name)?.parent() {
            Some(parent) => fs::create_dir_all(parent),
            None => Ok(()),
        }
    }
}

impl DestTree for FsDest {
    fn len(&self, name: &str) -> Option<u64> {
        fs::metadata(self.target(name).ok()?)
            .ok()
            .filter(fs::Metadata::is_file)
            .map(|m| m.len())
    }

    fn create(&self, name: &str) -> io::Result<Box<dyn Write + Send>> {
        self.target(name)?;
        fs::create_dir_all(&self.dir)?;
        self.mark_started()?;
        self.make_parents(name)?;
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(self.part(name))?;
        Ok(PartWriter::boxed(file))
    }

    fn commit(&self, name: &str) -> io::Result<()> {
        let target = self.target(name)?;
        let part = self.part(name);
        OpenOptions::new().write(true).open(&part)?.sync_all()?;
        // Windows does not rename over an existing file the way other systems do.
        if target.exists() {
            fs::remove_file(&target)?;
        }
        fs::rename(part, target)
    }

    fn abandon(&self, name: &str) {
        if self.target(name).is_ok() {
            let _ = fs::remove_file(self.part(name));
        }
    }

    fn part_len(&self, name: &str) -> Option<u64> {
        self.target(name).ok()?;
        fs::metadata(self.part(name))
            .ok()
            .filter(fs::Metadata::is_file)
            .map(|m| m.len())
    }

    fn read_part(&self, name: &str, offset: u64) -> io::Result<Box<dyn Read + Send>> {
        self.target(name)?;
        read_from(&self.part(name), offset)
    }

    fn append(&self, name: &str) -> io::Result<Box<dyn Write + Send>> {
        self.target(name)?;
        let file = OpenOptions::new().append(true).open(self.part(name))?;
        Ok(PartWriter::boxed(file))
    }

    fn remove(&self, name: &str) {
        if let Ok(target) = self.target(name)
            && self.no_link_on_the_way(name)
        {
            // A link or a folder of that name is none of ours: only a plain file is taken away.
            if fs::symlink_metadata(&target).is_ok_and(|m| m.is_file()) {
                let _ = fs::remove_file(target);
            }
            let _ = fs::remove_file(self.part(name));
        }
    }

    fn free_space(&self) -> Option<u64> {
        self.free.as_ref().and_then(|f| f())
    }

    fn unfinished(&self) -> bool {
        self.has_unfinished()
    }

    fn list_files(&self) -> Option<Vec<String>> {
        let (mut out, mut folders) = (Vec::new(), 0usize);
        self.walk("", Level::Top, &mut out, &mut folders)?;
        out.sort();
        Some(out)
    }

    fn remove_folder(&self, name: &str) {
        if let Ok(target) = self.target(name)
            && self.no_link_on_the_way(name)
            && fs::symlink_metadata(&target).is_ok_and(|m| m.is_dir())
        {
            // Only an empty folder goes; the system refuses any other.
            let _ = fs::remove_dir(target);
        }
    }
}

/// Which of the places an import writes to a folder of [`DestTree::list_files`]'s walk is.
#[derive(Clone, Copy)]
enum Level {
    /// The game-data folder itself: its files, and `Content`.
    Top,
    /// `Content`: its files, `SeriousSam2` and a folder per mod.
    Content,
    /// `Content/SeriousSam2` and below it, as deep as the walk goes.
    Language,
    /// A mod's folder: its files, nothing below.
    Mod,
}

/// The most folders and files [`DestTree::list_files`] looks at, and the deepest it goes: a guard against a folder that is huge or loops.
const LIST_FOLDERS: usize = 4_000;
const LIST_FILES: usize = 40_000;
const LIST_DEPTH: usize = 14;

impl FsDest {
    /// Whether no part of `name` (a path below the folder, checked by [`Self::target`]) is a link, so that the path stays inside the folder.
    fn no_link_on_the_way(&self, name: &str) -> bool {
        let mut path = self.dir.clone();
        for part in name.split('/') {
            path.push(part);
            if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
                return false;
            }
        }
        true
    }

    /// One folder of the walk of [`DestTree::list_files`]. `None` ends the whole walk: something could not be read or a limit was reached.
    fn walk(
        &self,
        rel: &str,
        level: Level,
        out: &mut Vec<String>,
        folders: &mut usize,
    ) -> Option<()> {
        *folders += 1;
        if *folders > LIST_FOLDERS || rel.split('/').count() > LIST_DEPTH {
            return None;
        }
        let path = if rel.is_empty() {
            self.dir.clone()
        } else {
            self.dir.join(rel)
        };
        let entries = match fs::read_dir(&path) {
            Ok(entries) => entries,
            // A folder that is not there holds nothing.
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Some(()),
            Err(_) => return None,
        };
        for entry in entries {
            let entry = entry.ok()?;
            // Does not follow links: a link is neither listed nor entered.
            let kind = entry.file_type().ok()?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if kind.is_symlink() {
                continue;
            }
            let child = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            if kind.is_file() {
                if out.len() >= LIST_FILES {
                    return None;
                }
                out.push(child);
            } else if kind.is_dir() {
                let [first, second] = ss2_vfs::LANGUAGE_ROOT;
                let next = match level {
                    Level::Top if name.eq_ignore_ascii_case(first) => Some(Level::Content),
                    Level::Content if name.eq_ignore_ascii_case(second) => Some(Level::Language),
                    Level::Content => Some(Level::Mod),
                    Level::Language => Some(Level::Language),
                    Level::Top | Level::Mod => None,
                };
                if let Some(next) = next {
                    self.walk(&child, next, out, folders)?;
                }
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::copy::{CHECKED_TAIL, copy_all};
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
        // The marker stays until the app has checked the copy and calls `finish`.
        assert_eq!(
            names,
            [UNFINISHED_MARKER, "All_PC_01.gro", "Patch_02_068.gro"]
        );
        assert!(copy_unfinished(&out), "whole files, but not checked yet");
        dest.finish().unwrap();
        dest.finish().unwrap();
        assert!(!copy_unfinished(&out));
        // The second run finds both files finished.
        let again = copy_all(&source, &dest, &p, &Progress::new(), &Cancel::default()).unwrap();
        assert_eq!((again.copied, again.resumed), (0, 2));
    }

    /// T03-061: a mod goes below `Content` under the spelling the engine looks for, its descriptors are the last files written, and a
    /// mod that is taken away leaves no file and no piece (a folder of the same name is not touched).
    #[test]
    fn a_mod_is_copied_into_content_and_can_be_taken_away_whole() {
        let from = tempfile::tempdir().unwrap();
        let to = tempfile::tempdir().unwrap();
        write(from.path(), "Sam/All_PC_01.gro", b"base");
        write(from.path(), "Sam/content/Alpha/Alpha.gro", b"overlay");
        write(
            from.path(),
            "Sam/content/Alpha/ReplaceHistory.txt",
            b"\"a\" \"b\"",
        );
        write(from.path(), "Sam/content/Alpha/Alpha.dll", b"mz");
        write(
            from.path(),
            "Sam/content/Alpha.mod",
            b"MODULES = Sam2Game ;",
        );
        write(from.path(), "Sam/content/Alpha.nfo", b"NAME = \"A\" ;");
        write(
            from.path(),
            "Sam/content/CurrentMod.txt",
            b"CURRENTMOD = Alpha.mod ;",
        );
        let source = FsSource::new(from.path());
        let dest = FsDest::new(to.path().join("game-data"));
        let p = plan(&source).unwrap();
        let report = copy_all(&source, &dest, &p, &Progress::new(), &Cancel::default()).unwrap();
        assert_eq!((report.copied, report.mods), (5, 1));
        let out = to.path().join("game-data");
        assert_eq!(
            fs::read(out.join("Content/Alpha/Alpha.gro")).unwrap(),
            b"overlay"
        );
        assert_eq!(
            fs::read(out.join("Content/Alpha.mod")).unwrap(),
            b"MODULES = Sam2Game ;"
        );
        assert!(!out.join("Content/Alpha/Alpha.dll").exists());
        assert!(!out.join("Content/CurrentMod.txt").exists());
        // Taken away: the files, a piece, and nothing else.
        write(&out, "Content/Alpha/Alpha.gro.part", b"x");
        for file in &p.mods[0].files {
            dest.remove(&file.name);
        }
        dest.remove("../outside");
        assert!(!out.join("Content/Alpha/Alpha.gro").exists());
        assert!(!out.join("Content/Alpha/Alpha.gro.part").exists());
        assert!(!out.join("Content/Alpha.mod").exists());
        assert!(out.join("All_PC_01.gro").is_file());
        fs::create_dir_all(out.join("Content/Folder.gro")).unwrap();
        dest.remove("Content/Folder.gro");
        assert!(
            out.join("Content/Folder.gro").is_dir(),
            "only a plain file is removed"
        );
    }

    /// T10-197: language files go below the folder under their paths; a second choice of the folder copies only what is missing, and
    /// a piece left in a folder of them is gone on with.
    #[test]
    fn language_files_are_copied_into_their_folders_and_a_second_run_copies_only_what_is_missing() {
        let from = tempfile::tempdir().unwrap();
        let to = tempfile::tempdir().unwrap();
        write(from.path(), "Sam/All_PC_01.gro", b"archive");
        write(
            from.path(),
            "Sam/content/seriousSAM2/Locales/rus/Game.tbl",
            b"table",
        );
        write(
            from.path(),
            "Sam/Content/SeriousSam2/Locales/rus/Content/SeriousSam2/Sounds/a.wav",
            b"RIFFvoice",
        );
        write(
            from.path(),
            "Sam/Content/SeriousSam2/Models/a.mdl",
            b"model",
        );
        let source = FsSource::new(from.path());
        let out = to.path().join("game-data");
        // Before: the player imported the archives only (as 0.1.2 and before did).
        write(&out, "All_PC_01.gro", b"archive");
        let dest = FsDest::new(&out);
        let p = plan(&source).unwrap();
        let report = copy_all(&source, &dest, &p, &Progress::new(), &Cancel::default()).unwrap();
        assert_eq!((report.copied, report.resumed), (2, 1));
        assert_eq!(
            fs::read(out.join("content/seriousSAM2/Locales/rus/Game.tbl")).unwrap(),
            b"table"
        );
        assert_eq!(
            fs::read(out.join("Content/SeriousSam2/Locales/rus/Content/SeriousSam2/Sounds/a.wav"))
                .unwrap(),
            b"RIFFvoice"
        );
        assert!(!out.join("Content/SeriousSam2/Models").exists());
        assert!(dest.has_unfinished(), "the marker, until the check passes");
        dest.finish().unwrap();
        let again = copy_all(&source, &dest, &p, &Progress::new(), &Cancel::default()).unwrap();
        assert_eq!((again.copied, again.resumed), (0, 3));
        assert!(
            !dest.has_unfinished(),
            "nothing was written, so no marker came back"
        );
        // The game finds the copy as it finds the install.
        let loose = ss2_vfs::LooseLanguageFiles::scan(&out).unwrap();
        assert_eq!(loose.file_count(), 2);
        assert_eq!(loose.languages(), ["rus"]);
    }

    #[test]
    fn a_language_file_cut_off_in_a_folder_is_gone_on_with() {
        let from = tempfile::tempdir().unwrap();
        let to = tempfile::tempdir().unwrap();
        let whole = pattern("Game.tbl", 5_000);
        write(from.path(), "All_PC_01.gro", b"archive");
        write(
            from.path(),
            "Content/SeriousSam2/Locales/rus/Game.tbl",
            &whole,
        );
        write(to.path(), "All_PC_01.gro", b"archive");
        write(
            to.path(),
            "Content/SeriousSam2/Locales/rus/Game.tbl.part",
            &whole[..2_000],
        );
        let source = FsSource::new(from.path());
        let dest = FsDest::new(to.path());
        let p = plan(&source).unwrap();
        let report = copy_all(&source, &dest, &p, &Progress::new(), &Cancel::default()).unwrap();
        assert_eq!((report.copied, report.continued), (1, 1));
        assert_eq!(report.bytes_copied, 3_000);
        assert_eq!(
            fs::read(to.path().join("Content/SeriousSam2/Locales/rus/Game.tbl")).unwrap(),
            whole
        );
        assert!(
            !to.path()
                .join("Content/SeriousSam2/Locales/rus/Game.tbl.part")
                .exists()
        );
    }

    /// T10-197: the destination refuses a name that could leave its folder, whatever the plan said.
    #[test]
    fn the_destination_never_writes_outside_its_folder() {
        let outer = tempfile::tempdir().unwrap();
        let inside = outer.path().join("game-data");
        let dest = FsDest::new(&inside);
        for bad in [
            "../x.tbl",
            "a/../../x.tbl",
            "/abs.tbl",
            "c:x.tbl",
            "a\\b.tbl",
            "",
        ] {
            assert!(dest.create(bad).is_err(), "{bad:?}");
            assert!(dest.append(bad).is_err(), "{bad:?}");
            assert!(dest.read_part(bad, 0).is_err(), "{bad:?}");
            assert!(dest.commit(bad).is_err(), "{bad:?}");
            assert_eq!(dest.len(bad), None);
            assert_eq!(dest.part_len(bad), None);
            dest.abandon(bad);
        }
        assert!(!outer.path().join("x.tbl").exists() && !outer.path().join("x.tbl.part").exists());
        assert!(!inside.join("x.tbl.part").exists());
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

    /// T03-060: a piece on the disk is gone on with, past the size after which it is stored, and ends as the source's file.
    #[test]
    fn a_piece_on_the_disk_is_gone_on_with() {
        let from = tempfile::tempdir().unwrap();
        let to = tempfile::tempdir().unwrap();
        let size = CHECKED_TAIL + SYNC_EVERY + 5_000_000;
        let whole = pattern("All_PC_01.gro", size);
        write(from.path(), "All_PC_01.gro", &whole);
        let kept = (CHECKED_TAIL + 3_000_000) as usize;
        write(to.path(), "All_PC_01.gro.part", &whole[..kept]);
        let source = FsSource::new(from.path());
        let dest = FsDest::new(to.path());
        let p = plan(&source).unwrap();
        let report = copy_all(&source, &dest, &p, &Progress::new(), &Cancel::default()).unwrap();
        assert_eq!((report.copied, report.continued), (1, 1));
        assert_eq!(report.bytes_copied, size - kept as u64);
        assert!(fs::read(to.path().join("All_PC_01.gro")).unwrap() == whole);
        assert!(!to.path().join("All_PC_01.gro.part").exists());
    }

    /// T03-141: a copy of 0.1.0 has neither marker nor piece and counts as whole; a begun one counts as not finished until
    /// `finish`, and a piece alone is enough.
    #[test]
    fn a_folder_is_an_unfinished_copy_while_it_has_the_marker_or_a_piece() {
        let to = tempfile::tempdir().unwrap();
        assert!(!copy_unfinished(to.path()), "an empty folder");
        write(to.path(), "All_PC_01.gro", b"whole");
        assert!(!copy_unfinished(to.path()), "a copy of an older version");
        write(to.path(), "Movies_PC_01.gro.part", b"half");
        assert!(copy_unfinished(to.path()));
        let to = tempfile::tempdir().unwrap();
        let dest = FsDest::new(to.path());
        assert!(!dest.has_unfinished());
        // The first file made by a copy writes the marker; the one after it leaves it as it is.
        drop(dest.create("Patch_02_068.gro").unwrap());
        assert!(to.path().join(UNFINISHED_MARKER).is_file());
        dest.abandon("Patch_02_068.gro");
        assert!(dest.has_unfinished(), "the marker alone");
        dest.finish().unwrap();
        assert!(!dest.has_unfinished());
        assert!(!FsDest::new(to.path().join("not-there")).has_unfinished());
    }

    /// T03-164: an import into a whole copy leaves the game playable wherever it stops, is gone on with by the next one, and
    /// does not outlive its end; a copy that lost a damaged archive is not whole any more.
    #[test]
    fn another_import_into_a_whole_copy_does_not_make_it_unfinished() {
        let to = tempfile::tempdir().unwrap();
        write(to.path(), "All_PC_01.gro", b"whole");
        let dest = FsDest::new(to.path());
        // Cut off in the middle of a file: its piece stays.
        drop(dest.create("Patch_02_070.gro").unwrap());
        assert!(to.path().join("Patch_02_070.gro.part").is_file());
        assert!(!copy_unfinished(to.path()), "the game can be played");
        assert!(dest.has_unfinished() && dest.unfinished(), "to go on with");
        // The next try finds the piece and the mark, and is still the same kind.
        drop(dest.create("Patch_02_070.gro").unwrap());
        assert!(!copy_unfinished(to.path()));
        dest.commit("Patch_02_070.gro").unwrap();
        dest.finish().unwrap();
        assert!(!dest.has_unfinished());

        drop(dest.create("Patch_02_070.gro").unwrap());
        assert_eq!(dest.remove_damaged(&["All_PC_01.gro".into()]).len(), 1);
        assert!(copy_unfinished(to.path()));
        dest.finish().unwrap();
        assert!(!dest.has_unfinished(), "both marks are gone");
    }

    /// T03-171: a try that was stopped in the middle of an archive, and then a whole import of a folder without that archive.
    #[test]
    fn a_piece_of_another_source_does_not_outlive_a_whole_import() {
        for had_a_game in [false, true] {
            let (from, to) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            if had_a_game {
                write(to.path(), "All_PC_01.gro", b"whole");
            }
            let dest = FsDest::new(to.path());
            drop(dest.create("Extra_PC_01.gro").unwrap());
            write(to.path(), "notes.part", b"not ours");
            assert_eq!(copy_unfinished(to.path()), !had_a_game);
            write(from.path(), "All_PC_01.gro", b"whole");
            let source = FsSource::new(from.path());
            let p = plan(&source).unwrap();
            copy_all(&source, &dest, &p, &Progress::new(), &Cancel::default()).unwrap();
            dest.finish().unwrap();
            assert!(!to.path().join("Extra_PC_01.gro.part").exists());
            assert!(to.path().join("All_PC_01.gro").is_file());
            // Nobody asked for that one to go.
            fs::remove_file(to.path().join("notes.part")).unwrap();
            assert!(!copy_unfinished(to.path()), "a game before: {had_a_game}");
        }
    }

    #[test]
    fn only_plain_archive_names_in_the_folder_are_removed_as_damaged() {
        let outer = tempfile::tempdir().unwrap();
        let to = outer.path().join("game-data");
        write(&to, "All_PC_02.gro", b"bad");
        write(&to, "All_PC_02.gro.part", b"piece");
        write(&to, "All_PC_01.gro", b"good");
        write(&to, "notes.txt", b"mine");
        write(outer.path(), "Elsewhere.gro", b"not ours");
        let dest = FsDest::new(&to);
        let asked = [
            "All_PC_02.gro".to_owned(),
            "../Elsewhere.gro".to_owned(),
            "sub/All_PC_01.gro".to_owned(),
            "..\\Elsewhere.gro".to_owned(),
            "notes.txt".to_owned(),
            "Missing.gro".to_owned(),
            String::new(),
            "..".to_owned(),
        ];
        assert_eq!(dest.remove_damaged(&asked), ["All_PC_02.gro"]);
        assert!(!to.join("All_PC_02.gro").exists() && !to.join("All_PC_02.gro.part").exists());
        assert!(to.join("All_PC_01.gro").is_file() && to.join("notes.txt").is_file());
        assert!(outer.path().join("Elsewhere.gro").is_file());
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
