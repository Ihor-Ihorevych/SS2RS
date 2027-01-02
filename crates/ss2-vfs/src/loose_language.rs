//! The loose files that carry a language, read over the archives (T10-197).
//!
//! A language edition of the game (a Russian one, say) does not put everything in `.gro` archives. Beside them, in the install
//! folder, lie loose files and folders: `Content/SeriousSam2/Locales/<language>/` with its tables, texts, fonts, voices and
//! films, and loose replacements of some files at their ordinary paths. The original reads them over the archives; before T10-197
//! this engine mounted only the `.gro` files, and a player of such an edition got English.
//!
//! [`LooseLanguageFiles`] is a layer of **those files and no others**. [`mount_install`](crate::mount_install) mounts it over the
//! archives as a soft layer ([`LayeredVfs::mount_soft`](crate::LayeredVfs::mount_soft)): a file that cannot be read, or is damaged,
//! is logged once and the archive's copy is read instead. An install with no such file gets no layer and is read exactly as before.
//!
//! # The allow-list
//!
//! What may come from a loose file is decided in one place, [`is_language_file`], and the phone's import copies exactly the same
//! files ([`is_language_path`]). Everything is under `Content/SeriousSam2/`, and is one of:
//!
//! * **anything below `Locales/`** (the language folders; programs and archives excepted). `Locales/<language>/Content/...` repeats
//!   the path of the file it replaces ([`LocalizedVfs`](crate::LocalizedVfs) takes it for the chosen language), and `.tbl` tables lie
//!   there or directly in `Locales/`;
//! * **anything below `Fonts/`** (the fonts and the pictures their letters are in);
//! * **texts** at their ordinary path: `.tbl .dsc .srt .crt`, and `.nfo` except below `Levels/` and `Demos/` (a level's `.nfo`
//!   says which maps are for co-op, so it is part of what a level is);
//! * **sounds and films**: `.wav .ogg .ogv`, the kinds the sound and movie loaders read.
//!
//! **Why only these.** In co-op the host decides everything and a guest is a replica, but both must start from the same levels,
//! models, scripts and tables of the game; a half-edited `.wld` or `.mdl` beside the archives must not break a level, and two
//! players of the same game with a different loose model must not see different games. Text, fonts, voices and films change what
//! is shown and heard, not what the simulation is, so they may come from a loose file in normal play. Not read: `.wld .mdl .ep .rsc
//! .mac .ans .tex` (outside fonts) `.ini .cfg` and every other kind, and nothing outside `Content/SeriousSam2/`. (The developer
//! mode, [`LooseContent`](crate::LooseContent), serves all of `Content` and is unchanged.) The one exception to the exception, the
//! player's own `Sam2.ini`, is read by the app by [`find_ignoring_case`].
//!
//! # Cost
//!
//! The files are looked for **once**, when the install is mounted: one walk of `Content/SeriousSam2/` (the folders are found
//! ignoring case, as the game's paths are; Android and Linux file systems are not), bounded in depth and in the number of entries
//! looked at, and no file is opened. A read costs the same as a read of any layer: an index lookup, then the file.
//!
//! # Text files
//!
//! A text of an edition may be in an 8-bit code page with no mark. Where the file's place says it is Cyrillic (below
//! `Locales/rus/`, a name ending in `_rus`, or an edition whose only language folders are Cyrillic), such a file is handed on as
//! UTF-8 (`ss2_core::text::EightBitPage`), so that every later reader, which takes Windows-1252 for it, reads the letters right.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use ss2_core::text::{EightBitPage, recode_to_utf8};
use ss2_core::{Error, Result};

use crate::{DirEntry, EntryKind, ReadSeek, Stat, Vfs, VfsPath};

/// The name of the layer in [`LayeredVfs::layer_names`](crate::LayeredVfs::layer_names).
pub const LOOSE_LANGUAGE_LAYER: &str = "loose language files";

/// The folder of the game's own content below the install, as a [`VfsPath`] prefix.
const GAME_DIR: &str = "content/serioussam2";
/// Folders deeper than this below `Content/SeriousSam2/` are not looked into.
const MAX_DEPTH: usize = 12;
/// How many directory entries one walk looks at, at most (a guard against a folder of a million files).
const MAX_ENTRIES: usize = 50_000;
/// How many files are kept, at most.
const MAX_FILES: usize = 20_000;

/// Kinds that are never taken, not even from `Locales/`: archives and programs.
const NEVER: [&str; 12] = [
    "gro", "exe", "dll", "so", "dylib", "bat", "cmd", "sh", "ps1", "apk", "msi", "jar",
];
/// Texts that may come from a loose file at their ordinary path.
const TEXT_KINDS: [&str; 4] = ["tbl", "dsc", "srt", "crt"];
/// Sounds and films the loaders read.
const SOUND_KINDS: [&str; 3] = ["wav", "ogg", "ogv"];
/// Kinds read as text, so that a file in an 8-bit code page can be handed on as UTF-8.
const READ_AS_TEXT: [&str; 6] = ["tbl", "dsc", "srt", "crt", "nfo", "txt"];

/// Whether the file at `path` (relative to the install folder, so `content/serioussam2/...`) is one that may come from a loose
/// file in normal play. See the module for the list and the reason; this is the only place that decides it.
#[must_use]
pub fn is_language_file(path: &VfsPath) -> bool {
    let Some(rest) = path
        .as_str()
        .strip_prefix(GAME_DIR)
        .and_then(|rest| rest.strip_prefix('/'))
    else {
        return false;
    };
    let extension = path.extension();
    if extension.is_some_and(|ext| NEVER.contains(&ext)) {
        return false;
    }
    if rest.starts_with("locales/") || rest.starts_with("fonts/") {
        return true;
    }
    match extension {
        Some(ext) if TEXT_KINDS.contains(&ext) || SOUND_KINDS.contains(&ext) => true,
        Some("nfo") => !(rest.starts_with("levels/") || rest.starts_with("demos/")),
        _ => false,
    }
}

/// [`is_language_file`] for a path written as the install has it (any case, either separator). A path that cannot be a [`VfsPath`]
/// (`..`, a drive, a control character) is not one. The phone's import uses this.
#[must_use]
pub fn is_language_path(relative: &str) -> bool {
    VfsPath::new(relative).is_ok_and(|path| is_language_file(&path))
}

/// The two folder names the loose language files lie below, in order (`Content`, then `SeriousSam2`).
pub const LANGUAGE_ROOT: [&str; 2] = ["Content", "SeriousSam2"];

/// The limits of a walk (smaller ones are for tests).
#[derive(Clone, Copy, Debug)]
struct Limits {
    depth: usize,
    entries: usize,
    files: usize,
}

const LIMITS: Limits = Limits {
    depth: MAX_DEPTH,
    entries: MAX_ENTRIES,
    files: MAX_FILES,
};

/// What the walk found.
struct Indexed {
    host: PathBuf,
    size: u64,
    page: EightBitPage,
}

struct Inner {
    files: BTreeMap<VfsPath, Indexed>,
    /// Every directory that has a file below it, with its children by name.
    children: BTreeMap<VfsPath, BTreeMap<String, EntryKind>>,
    /// The language folders of `Locales/`, lower case.
    languages: Vec<String>,
    /// The walk stopped at a limit: some files may be missing.
    truncated: bool,
    /// The files already complained of.
    complained: Mutex<BTreeSet<VfsPath>>,
}

/// The loose language files of an install, indexed once; clones share the index. A [`Vfs`] over those files only.
#[derive(Clone)]
pub struct LooseLanguageFiles {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for LooseLanguageFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LooseLanguageFiles")
            .field("files", &self.inner.files.len())
            .field("languages", &self.inner.languages)
            .finish()
    }
}

/// Whether two names of files differ in case at most, in any alphabet (a mod's folder may be called `Зима`).
fn same_but_for_case(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b) || a.to_lowercase() == b.to_lowercase()
}

/// The folders of `dir` called `name` ignoring case, in name order. A file system that tells the cases apart may have several.
#[must_use]
pub fn folders_ignoring_case(dir: &Path, name: &str) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let file_name = entry.file_name().into_string().ok()?;
            (same_but_for_case(&file_name, name) && entry.file_type().ok()?.is_dir())
                .then(|| (file_name, entry.path()))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, path)| path).collect()
}

/// The file at `relative` below `root`, the names matched ignoring case (`Content/SeriousSam2/Sam2.ini` finds
/// `content/seriousSAM2/SAM2.INI`). The exact spelling is tried first, so a file system that does not care about case answers at
/// once. `None` when there is no such file, or `relative` has a `..` in it.
#[must_use]
pub fn find_ignoring_case(root: &Path, relative: &str) -> Option<PathBuf> {
    let parts: Vec<&str> = relative
        .split(['/', '\\'])
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    if parts.contains(&"..") || relative.contains(':') {
        return None;
    }
    let exact = root.join(relative);
    if exact.is_file() {
        return Some(exact);
    }
    let mut at = vec![root.to_path_buf()];
    for (index, part) in parts.iter().enumerate() {
        let last = index + 1 == parts.len();
        let mut next = BTreeSet::new();
        for dir in &at {
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let matches = entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| same_but_for_case(name, part));
                let wanted = entry
                    .file_type()
                    .is_ok_and(|kind| if last { kind.is_file() } else { kind.is_dir() });
                if matches && wanted {
                    next.insert(entry.path());
                }
            }
        }
        if next.is_empty() {
            return None;
        }
        at = next.into_iter().collect();
    }
    at.into_iter().next()
}

struct Walk {
    limits: Limits,
    files: BTreeMap<VfsPath, (PathBuf, u64)>,
    seen: usize,
    /// Something was left out.
    truncated: bool,
    /// A limit of the whole walk was met: nothing more is looked at.
    stop: bool,
}

impl Walk {
    fn directory(&mut self, host: &Path, prefix: &str, depth: usize) {
        if depth > self.limits.depth {
            self.truncated = true;
            return;
        }
        let Ok(entries) = fs::read_dir(host) else {
            return;
        };
        // Name order, so that two names that differ in case only are always settled the same way.
        let mut entries: Vec<(String, fs::DirEntry)> = entries
            .flatten()
            .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry)))
            .collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, entry) in entries {
            self.seen += 1;
            if self.seen > self.limits.entries || self.files.len() >= self.limits.files {
                self.truncated = true;
                self.stop = true;
                return;
            }
            // Links are not followed: what a link points at may be anywhere.
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = format!("{prefix}/{name}");
            if kind.is_dir() {
                self.directory(&entry.path(), &path, depth + 1);
                if self.stop {
                    return;
                }
            } else if kind.is_file()
                && let Ok(path) = VfsPath::new(&path)
                && is_language_file(&path)
                && let Ok(meta) = entry.metadata()
            {
                self.files
                    .entry(path)
                    .or_insert_with(|| (entry.path(), meta.len()));
            }
        }
    }
}

impl LooseLanguageFiles {
    /// Look for the loose language files of the install in `dir`; `None` when there are none (an install of the English game), so
    /// that nothing is mounted for it.
    #[must_use]
    pub fn scan(dir: &Path) -> Option<Self> {
        Self::scan_with(dir, LIMITS)
    }

    fn scan_with(dir: &Path, limits: Limits) -> Option<Self> {
        let mut walk = Walk {
            limits,
            files: BTreeMap::new(),
            seen: 0,
            truncated: false,
            stop: false,
        };
        let mut folders = vec![dir.to_path_buf()];
        for name in LANGUAGE_ROOT {
            folders = folders
                .iter()
                .flat_map(|folder| folders_ignoring_case(folder, name))
                .collect();
        }
        for folder in folders {
            walk.directory(&folder, GAME_DIR, 0);
        }
        if walk.files.is_empty() {
            return None;
        }
        let mut languages: Vec<String> = walk
            .files
            .keys()
            .filter_map(|path| {
                let rest = path
                    .as_str()
                    .strip_prefix(GAME_DIR)?
                    .strip_prefix("/locales/")?;
                let (language, _) = rest.split_once('/')?;
                Some(language.to_owned())
            })
            .collect();
        languages.sort();
        languages.dedup();
        // An edition whose only languages are Cyrillic wrote its loose texts in one.
        let cyrillic_edition = !languages.is_empty()
            && languages
                .iter()
                .all(|l| EightBitPage::for_locale(l) == EightBitPage::Windows1251);
        let mut children: BTreeMap<VfsPath, BTreeMap<String, EntryKind>> = BTreeMap::new();
        let mut files = BTreeMap::new();
        for (path, (host, size)) in walk.files {
            let mut child = path.clone();
            let mut kind = EntryKind::File;
            while let Some(parent) = child.parent() {
                if let Some(name) = child.file_name() {
                    children
                        .entry(parent.clone())
                        .or_default()
                        .insert(name.to_owned(), kind);
                }
                child = parent;
                kind = EntryKind::Dir;
            }
            let page = EightBitPage::for_path(path.as_str()).unwrap_or(if cyrillic_edition {
                EightBitPage::Windows1251
            } else {
                EightBitPage::Windows1252
            });
            files.insert(path, Indexed { host, size, page });
        }
        Some(Self {
            inner: Arc::new(Inner {
                files,
                children,
                languages,
                truncated: walk.truncated,
                complained: Mutex::new(BTreeSet::new()),
            }),
        })
    }

    /// How many files are indexed.
    #[must_use]
    pub fn file_count(&self) -> usize {
        self.inner.files.len()
    }

    /// The language folders of `Locales/` these files have, lower case, sorted.
    #[must_use]
    pub fn languages(&self) -> &[String] {
        &self.inner.languages
    }

    /// Whether the walk stopped at a limit, so that some files may be missing.
    #[must_use]
    pub fn truncated(&self) -> bool {
        self.inner.truncated
    }

    /// Whether `path` is one of the files.
    #[must_use]
    pub fn contains(&self, path: &VfsPath) -> bool {
        self.inner.files.contains_key(path)
    }

    /// The files by group, for the log and for `ss2-doctor`: `locales/rus 10, movies 74, sounds 7` (the folder of the game's content
    /// they lie in, a language folder of `Locales/` by its own name). Names and numbers only, never what a file holds.
    #[must_use]
    pub fn groups(&self) -> Vec<(String, usize)> {
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for path in self.inner.files.keys() {
            let rest = path
                .as_str()
                .strip_prefix(GAME_DIR)
                .and_then(|rest| rest.strip_prefix('/'))
                .unwrap_or_default();
            let mut parts = rest.split('/');
            let group = match (parts.next(), parts.next(), parts.next()) {
                (Some("locales"), Some(language), Some(_)) => format!("locales/{language}"),
                (Some(first), Some(_), _) => first.to_owned(),
                _ => "(the game's folder itself)".to_owned(),
            };
            *counts.entry(group).or_default() += 1;
        }
        counts.into_iter().collect()
    }

    /// One line that says which loose language files are read over the archives.
    #[must_use]
    pub fn summary(&self) -> String {
        let groups: Vec<String> = self
            .groups()
            .into_iter()
            .map(|(name, count)| format!("{name} {count}"))
            .collect();
        format!(
            "loose language files read over the archives: {} ({}){}",
            self.file_count(),
            groups.join(", "),
            if self.truncated() {
                "; the folder was larger than the limit, the rest is not used"
            } else {
                ""
            }
        )
    }

    /// Say once, per file, that it was skipped; the error returned makes a soft layer give the archive's file instead.
    fn skipped(&self, path: &VfsPath, why: &str) -> Error {
        let first = self
            .inner
            .complained
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(path.clone());
        if first {
            ss2_core::logging::warn(&format!(
                "loose language file {path} is not used ({why}); the archive's file is read instead"
            ));
        }
        Error::invalid("loose language file", format!("{path}: {why}"))
    }

    fn indexed(&self, path: &VfsPath) -> Result<&Indexed> {
        self.inner
            .files
            .get(path)
            .ok_or_else(|| Error::NotFound(path.to_string()))
    }

    /// The whole file, checked: as long as it was when the folder was looked at, not empty, and what its kind starts with.
    fn bytes(&self, path: &VfsPath, file: &Indexed) -> Result<Vec<u8>> {
        let mut bytes = fs::read(&file.host).map_err(|e| self.skipped(path, &e.to_string()))?;
        self.check(path, file, bytes.len() as u64, bytes.first_chunk::<4>())?;
        if path
            .extension()
            .is_some_and(|ext| READ_AS_TEXT.contains(&ext))
            && let Some(utf8) = recode_to_utf8(&bytes, file.page)
        {
            bytes = utf8;
        }
        Ok(bytes)
    }

    fn check(
        &self,
        path: &VfsPath,
        file: &Indexed,
        len: u64,
        head: Option<&[u8; 4]>,
    ) -> Result<()> {
        if len == 0 {
            return Err(self.skipped(path, "it is empty"));
        }
        if len != file.size {
            return Err(self.skipped(path, "it changed after the game started"));
        }
        let magic: Option<&[u8; 4]> = match path.extension() {
            Some("wav") => Some(b"RIFF"),
            Some("ogg" | "ogv") => Some(b"OggS"),
            _ => None,
        };
        if let Some(magic) = magic
            && head != Some(magic)
        {
            return Err(self.skipped(path, "it is not a sound or film file"));
        }
        Ok(())
    }
}

impl Vfs for LooseLanguageFiles {
    fn stat(&self, path: &VfsPath) -> Result<Stat> {
        if let Some(file) = self.inner.files.get(path) {
            return Ok(Stat {
                kind: EntryKind::File,
                size: file.size,
            });
        }
        if self.inner.children.contains_key(path) {
            return Ok(Stat {
                kind: EntryKind::Dir,
                size: 0,
            });
        }
        Err(Error::NotFound(path.to_string()))
    }

    fn open(&self, path: &VfsPath) -> Result<Box<dyn ReadSeek>> {
        let file = self.indexed(path)?;
        // A text may be recoded, so it is read whole; a sound or a film is streamed.
        if path
            .extension()
            .is_some_and(|ext| READ_AS_TEXT.contains(&ext))
        {
            return Ok(Box::new(Cursor::new(self.bytes(path, file)?)));
        }
        let mut handle = File::open(&file.host).map_err(|e| self.skipped(path, &e.to_string()))?;
        let len = handle
            .metadata()
            .map_err(|e| self.skipped(path, &e.to_string()))?
            .len();
        let mut head = [0u8; 4];
        let got = handle.read(&mut head).unwrap_or(0);
        handle
            .seek(SeekFrom::Start(0))
            .map_err(|e| self.skipped(path, &e.to_string()))?;
        self.check(path, file, len, (got == 4).then_some(&head))?;
        Ok(Box::new(handle))
    }

    fn read(&self, path: &VfsPath) -> Result<Vec<u8>> {
        let file = self.indexed(path)?;
        self.bytes(path, file)
    }

    fn list(&self, dir: &VfsPath) -> Result<Vec<DirEntry>> {
        let children = self
            .inner
            .children
            .get(dir)
            .ok_or_else(|| Error::NotFound(dir.to_string()))?;
        Ok(children
            .iter()
            .map(|(name, kind)| DirEntry {
                name: name.clone(),
                kind: *kind,
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LayeredVfs, LocalizedVfs, MemoryVfs, locale_folders, mount_install};
    use ss2_testkit::fixtures::ZipBuilder;

    fn path(p: &str) -> VfsPath {
        VfsPath::new(p).unwrap()
    }

    fn write(dir: &Path, name: &str, bytes: &[u8]) {
        let file = dir.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, bytes).unwrap();
    }

    fn write_gro(dir: &Path, files: &[(&str, &[u8])]) {
        let mut b = ZipBuilder::new();
        for (name, data) in files {
            b = b.add(*name, data.to_vec());
        }
        fs::write(dir.join("All_PC_01.gro"), b.finish().unwrap()).unwrap();
    }

    /// A made-up sound: the first bytes of a RIFF file and some more.
    fn wav(tag: u8) -> Vec<u8> {
        let mut bytes = b"RIFF".to_vec();
        bytes.extend([tag; 12]);
        bytes
    }

    fn read_text(vfs: &dyn Vfs, name: &str) -> String {
        crate::decode_text(&vfs.read(&path(name)).unwrap())
    }

    #[test]
    fn the_list_allows_texts_fonts_sounds_and_locales_and_nothing_that_makes_a_level() {
        for allowed in [
            "Content/SeriousSam2/Locales/rus/Game.tbl",
            "Content/SeriousSam2/Locales/Game.tbl",
            "Content/SeriousSam2/Locales/rus/Content/SeriousSam2/Sounds/a.wav",
            "Content/SeriousSam2/Locales/rus/Content/SeriousSam2/Fonts/z.fnt",
            "Content/SeriousSam2/Levels/a/a.dsc",
            "Content/SeriousSam2/Movies/Ntsc/1_1_intro.srt",
            "Content/SeriousSam2/Movies/credits.crt",
            "Content/SeriousSam2/Movies/Ntsc/1_1_intro.OGV",
            "Content/SeriousSam2/Sounds/Voice/a.wav",
            "Content/SeriousSam2/Music/menu/menu.ogg",
            "Content/SeriousSam2/Fonts/seriouszurich_hd.fnt",
            "Content/SeriousSam2/Fonts/seriouszurich_hd.tex",
            "Content/SeriousSam2/Models/Player/a.nfo",
            "Content/SeriousSam2/Models/Player/a.dsc",
        ] {
            assert!(is_language_path(allowed), "{allowed}");
        }
        for refused in [
            "Content/SeriousSam2/Levels/a/a.wld",
            "Content/SeriousSam2/Levels/a/a.nfo",
            "Content/SeriousSam2/Demos/a.nfo",
            "Content/SeriousSam2/Models/Player/a.mdl",
            "Content/SeriousSam2/Models/Player/a.tex",
            "Content/SeriousSam2/Models/Player/a.ep",
            "Content/SeriousSam2/Menu/Main.rsc",
            "Content/SeriousSam2/Scripts/a.mac",
            "Content/SeriousSam2/Animations/a.ans",
            "Content/SeriousSam2/Sam2.ini",
            "Content/SeriousSam2/Config/user.cfg",
            "Content/SeriousSam2/Locales/rus/Bin/x.dll",
            "Content/SeriousSam2/Locales/rus/x.gro",
            "Content/SeriousSam2/Locales",
            "Content/SeriousSam2/Fonts",
            "Content/Other/a.dsc",
            "Content/a.dsc",
            "Bin/a.dsc",
            "DMMapList.txt",
            "ReadMe_RUS.html",
            "Content/SeriousSam2/../../Bin/a.dsc",
            "C:/Content/SeriousSam2/a.dsc",
            "",
        ] {
            assert!(!is_language_path(refused), "{refused}");
        }
    }

    #[test]
    fn an_install_without_loose_files_gets_no_layer() {
        let dir = tempfile::tempdir().unwrap();
        write_gro(dir.path(), &[("Content/SeriousSam2/a.dsc", b"base")]);
        write(dir.path(), "Content/SeriousSam2/Sam2.ini", b"x=1");
        write(dir.path(), "Content/SeriousSam2/Models/a.mdl", b"model");
        write(dir.path(), "Bin/x.dll", b"x");
        assert!(LooseLanguageFiles::scan(dir.path()).is_none());
        let vfs = mount_install(dir.path()).unwrap();
        assert_eq!(vfs.layer_names(), ["All_PC_01.gro"]);
        // No Content folder at all.
        let bare = tempfile::tempdir().unwrap();
        assert!(LooseLanguageFiles::scan(bare.path()).is_none());
    }

    #[test]
    fn a_loose_text_sound_and_font_win_over_the_archive_whatever_the_case() {
        let dir = tempfile::tempdir().unwrap();
        write_gro(
            dir.path(),
            &[
                ("Content/SeriousSam2/Levels/a.dsc", b"base text"),
                ("Content/SeriousSam2/Sounds/hi.wav", b"RIFF-archive"),
                ("Content/SeriousSam2/Fonts/f.fnt", b"archive font"),
                ("Content/SeriousSam2/Only.dsc", b"only in the archive"),
            ],
        );
        // Folder and file names in other cases than the archive's, as an edition may ship them.
        write(
            dir.path(),
            "CONTENT/seriouSSAM2/LEVELS/A.DSC",
            b"loose text",
        );
        write(dir.path(), "content/SERIOUSSAM2/sounds/Hi.WAV", &wav(1));
        write(dir.path(), "Content/SeriousSam2/FONTS/F.FNT", b"loose font");
        let vfs = mount_install(dir.path()).unwrap();
        assert_eq!(vfs.layer_names(), ["All_PC_01.gro", LOOSE_LANGUAGE_LAYER]);
        assert_eq!(
            read_text(&vfs, "content/serioussam2/levels/a.dsc"),
            "loose text"
        );
        assert_eq!(
            vfs.read(&path("Content/SeriousSam2/Sounds/hi.wav"))
                .unwrap(),
            wav(1)
        );
        assert_eq!(
            read_text(&vfs, "Content/SeriousSam2/Fonts/f.fnt"),
            "loose font"
        );
        assert_eq!(
            read_text(&vfs, "Content/SeriousSam2/Only.dsc"),
            "only in the archive"
        );
        // A sound is streamed from the file too.
        let mut streamed = Vec::new();
        vfs.open(&path("Content/SeriousSam2/Sounds/hi.wav"))
            .unwrap()
            .read_to_end(&mut streamed)
            .unwrap();
        assert_eq!(streamed, wav(1));
        assert_eq!(
            vfs.source_of(&path("Content/SeriousSam2/Sounds/hi.wav")),
            Some(LOOSE_LANGUAGE_LAYER)
        );
    }

    #[test]
    fn what_makes_a_level_stays_the_archives_even_when_a_loose_copy_lies_beside_them() {
        let dir = tempfile::tempdir().unwrap();
        write_gro(
            dir.path(),
            &[
                ("Content/SeriousSam2/Levels/a/a.wld", b"archive world"),
                (
                    "Content/SeriousSam2/Levels/a/a.nfo",
                    b"LEVEL\nNAME = \"A\"\n",
                ),
                ("Content/SeriousSam2/Models/m.mdl", b"archive model"),
                ("Content/SeriousSam2/Models/m.ep", b"archive params"),
                ("Content/SeriousSam2/Sam2.ini", b"archive ini"),
            ],
        );
        for (name, bytes) in [
            ("Levels/a/a.wld", &b"HALF WRITTEN"[..]),
            ("Levels/a/a.nfo", b"LEVEL\nNAME = \"Other\"\n"),
            ("Models/m.mdl", b"loose model"),
            ("Models/m.ep", b"loose params"),
            ("Sam2.ini", b"loose ini"),
            ("Menu/Main.rsc", b"loose menu"),
        ] {
            write(dir.path(), &format!("Content/SeriousSam2/{name}"), bytes);
        }
        // One real language file, so that the layer exists.
        write(
            dir.path(),
            "Content/SeriousSam2/Locales/rus/Game.tbl",
            b"1\nA.B=C\n",
        );
        let vfs = mount_install(dir.path()).unwrap();
        let read = |name: &str| String::from_utf8(vfs.read(&path(name)).unwrap()).unwrap();
        assert_eq!(read("Content/SeriousSam2/Levels/a/a.wld"), "archive world");
        assert_eq!(
            read("Content/SeriousSam2/Levels/a/a.nfo"),
            "LEVEL\nNAME = \"A\"\n"
        );
        assert_eq!(read("Content/SeriousSam2/Models/m.mdl"), "archive model");
        assert_eq!(read("Content/SeriousSam2/Models/m.ep"), "archive params");
        assert_eq!(read("Content/SeriousSam2/Sam2.ini"), "archive ini");
        assert!(!vfs.exists(&path("Content/SeriousSam2/Menu/Main.rsc")));
        assert_eq!(
            LooseLanguageFiles::scan(dir.path()).unwrap().file_count(),
            1,
            "only the table was indexed"
        );
    }

    #[test]
    fn a_language_folder_is_listed_and_the_chosen_language_reads_its_voices_and_texts() {
        let dir = tempfile::tempdir().unwrap();
        write_gro(
            dir.path(),
            &[
                (
                    "Content/SeriousSam2/Sounds/Voice/a.wav",
                    b"RIFF-english voice",
                ),
                ("Content/SeriousSam2/Levels/a.dsc", b"english"),
                ("Content/SeriousSam2/Models/m.mdl", b"model"),
            ],
        );
        write(
            dir.path(),
            "Content/SeriousSam2/Locales/RUS/Game.tbl",
            b"1\nA.B=Text\n",
        );
        write(
            dir.path(),
            "Content/SeriousSam2/Locales/RUS/Content/SeriousSam2/Sounds/Voice/a.wav",
            &wav(7),
        );
        write(
            dir.path(),
            "Content/SeriousSam2/Locales/RUS/Content/SeriousSam2/Levels/a.dsc",
            "русский".as_bytes(),
        );
        write(
            dir.path(),
            "Content/SeriousSam2/Locales/RUS/Content/SeriousSam2/Models/m.mdl",
            b"russian model",
        );
        let vfs = mount_install(dir.path()).unwrap();
        assert_eq!(locale_folders(&vfs), ["rus"]);
        let localized = LocalizedVfs::new(Arc::new(vfs));
        let voice = path("Content/SeriousSam2/Sounds/Voice/a.wav");
        let model = path("Content/SeriousSam2/Models/m.mdl");
        assert_eq!(localized.read(&voice).unwrap(), b"RIFF-english voice");
        localized.set_locale("rus");
        assert_eq!(localized.read(&voice).unwrap(), wav(7));
        assert_eq!(
            read_text(&localized, "Content/SeriousSam2/Levels/a.dsc"),
            "русский"
        );
        assert_eq!(
            localized.read(&model).unwrap(),
            b"model",
            "a model is never the language's"
        );
        localized.set_locale("enu");
        assert_eq!(localized.read(&voice).unwrap(), b"RIFF-english voice");
    }

    #[test]
    fn a_damaged_loose_file_is_skipped_and_the_archives_is_read() {
        let dir = tempfile::tempdir().unwrap();
        write_gro(
            dir.path(),
            &[
                ("Content/SeriousSam2/Sounds/a.wav", b"RIFF-archive a"),
                ("Content/SeriousSam2/Sounds/b.ogg", b"OggS-archive b"),
                ("Content/SeriousSam2/Sounds/c.wav", b"RIFF-archive c"),
                ("Content/SeriousSam2/Levels/a.dsc", b"archive text"),
                ("Content/SeriousSam2/Levels/b.dsc", b"archive text b"),
            ],
        );
        write(
            dir.path(),
            "Content/SeriousSam2/Sounds/a.wav",
            b"this is not a wave file",
        );
        write(dir.path(), "Content/SeriousSam2/Sounds/b.ogg", b"");
        write(dir.path(), "Content/SeriousSam2/Sounds/c.wav", &wav(3));
        write(dir.path(), "Content/SeriousSam2/Levels/a.dsc", b"");
        write(
            dir.path(),
            "Content/SeriousSam2/Levels/b.dsc",
            b"loose text b",
        );
        let vfs = mount_install(dir.path()).unwrap();
        // A file that is not what its kind is, an empty one: the archive's copy answers, for a read and for a stream.
        assert_eq!(
            vfs.read(&path("Content/SeriousSam2/Sounds/a.wav")).unwrap(),
            b"RIFF-archive a"
        );
        assert_eq!(
            vfs.read(&path("Content/SeriousSam2/Sounds/b.ogg")).unwrap(),
            b"OggS-archive b"
        );
        assert_eq!(
            read_text(&vfs, "Content/SeriousSam2/Levels/a.dsc"),
            "archive text"
        );
        let mut streamed = Vec::new();
        vfs.open(&path("Content/SeriousSam2/Sounds/a.wav"))
            .unwrap()
            .read_to_end(&mut streamed)
            .unwrap();
        assert_eq!(streamed, b"RIFF-archive a");
        // Whole ones are used, and a file changed after the start (as an editor or a copy in progress does) is not.
        assert_eq!(
            vfs.read(&path("Content/SeriousSam2/Sounds/c.wav")).unwrap(),
            wav(3)
        );
        assert_eq!(
            read_text(&vfs, "Content/SeriousSam2/Levels/b.dsc"),
            "loose text b"
        );
        write(
            dir.path(),
            "Content/SeriousSam2/Levels/b.dsc",
            b"longer, written after the game started",
        );
        assert_eq!(
            read_text(&vfs, "Content/SeriousSam2/Levels/b.dsc"),
            "archive text b"
        );
        // A file that vanished.
        fs::remove_file(dir.path().join("Content/SeriousSam2/Sounds/c.wav")).unwrap();
        assert_eq!(
            vfs.read(&path("Content/SeriousSam2/Sounds/c.wav")).unwrap(),
            b"RIFF-archive c"
        );
    }

    #[test]
    fn a_loose_file_with_no_archive_copy_that_is_damaged_is_simply_missing() {
        let dir = tempfile::tempdir().unwrap();
        write_gro(dir.path(), &[("Content/SeriousSam2/x.dsc", b"x")]);
        write(dir.path(), "Content/SeriousSam2/Sounds/only.wav", b"junk");
        let vfs = mount_install(dir.path()).unwrap();
        assert!(
            vfs.read(&path("Content/SeriousSam2/Sounds/only.wav"))
                .is_err()
        );
        assert!(
            vfs.open(&path("Content/SeriousSam2/Sounds/only.wav"))
                .is_err()
        );
    }

    #[test]
    fn a_windows_1251_table_of_a_russian_edition_reads_as_russian() {
        // "Здоровье" and "Броня" in Windows-1251, which is not UTF-8.
        let table = b"1\nHealthItem.Name=\xC7\xE4\xEE\xF0\xEE\xE2\xFC\xE5\nArmorItem.Name=\xC1\xF0\xEE\xED\xFF\n";
        let dir = tempfile::tempdir().unwrap();
        write_gro(dir.path(), &[("Content/SeriousSam2/x.dsc", b"x")]);
        write(
            dir.path(),
            "Content/SeriousSam2/Locales/rus/Game.tbl",
            table,
        );
        // A name that ends in _RUS, directly in Locales.
        write(
            dir.path(),
            "Content/SeriousSam2/Locales/Extra_RUS.tbl",
            b"1\nB.C=\xC4\xE0\n",
        );
        // A text at its ordinary path, in an edition whose only language is Russian.
        write(
            dir.path(),
            "Content/SeriousSam2/Levels/a.dsc",
            b"\xCF\xF0\xE8\xE2\xE5\xF2",
        );
        // A UTF-16 and a UTF-8 file are not touched.
        write(
            dir.path(),
            "Content/SeriousSam2/Levels/b.dsc",
            "Привет".as_bytes(),
        );
        write(
            dir.path(),
            "Content/SeriousSam2/Levels/c.dsc",
            &[0xFF, 0xFE, 0x1F, 0x04, 0x40, 0x04],
        );
        let vfs = mount_install(dir.path()).unwrap();
        let t = read_text(&vfs, "Content/SeriousSam2/Locales/rus/Game.tbl");
        assert!(
            t.contains("HealthItem.Name=Здоровье") && t.contains("ArmorItem.Name=Броня"),
            "{t}"
        );
        assert!(read_text(&vfs, "Content/SeriousSam2/Locales/Extra_RUS.tbl").contains("B.C=Да"));
        assert_eq!(
            read_text(&vfs, "Content/SeriousSam2/Levels/a.dsc"),
            "Привет"
        );
        assert_eq!(
            read_text(&vfs, "Content/SeriousSam2/Levels/b.dsc"),
            "Привет"
        );
        assert_eq!(read_text(&vfs, "Content/SeriousSam2/Levels/c.dsc"), "Пр");
    }

    #[test]
    fn a_german_file_stays_windows_1252_and_a_mixed_edition_keeps_its_ordinary_files_as_they_are() {
        let dir = tempfile::tempdir().unwrap();
        write_gro(dir.path(), &[("Content/SeriousSam2/x.dsc", b"x")]);
        write(
            dir.path(),
            "Content/SeriousSam2/Locales/deu/Content/SeriousSam2/Levels/a.dsc",
            b"Caf\xE9 f\xFCr",
        );
        write(
            dir.path(),
            "Content/SeriousSam2/Locales/rus/Game.tbl",
            b"1\nA.B=\xC4\xE0\n",
        );
        write(dir.path(), "Content/SeriousSam2/Levels/b.dsc", b"Caf\xE9");
        let vfs = mount_install(dir.path()).unwrap();
        assert_eq!(
            read_text(
                &vfs,
                "Content/SeriousSam2/Locales/deu/Content/SeriousSam2/Levels/a.dsc"
            ),
            "Caf\u{e9} f\u{fc}r"
        );
        assert_eq!(
            read_text(&vfs, "Content/SeriousSam2/Locales/rus/Game.tbl"),
            "1\nA.B=\u{414}\u{430}\n"
        );
        // Two languages, one of them not Cyrillic: nothing says what an ordinary file is, so it is read as before.
        assert_eq!(
            read_text(&vfs, "Content/SeriousSam2/Levels/b.dsc"),
            "Caf\u{e9}"
        );
    }

    #[test]
    fn the_walk_stops_at_its_limits_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..10 {
            write(
                dir.path(),
                &format!("Content/SeriousSam2/Sounds/s{i}.wav"),
                &wav(1),
            );
        }
        let all = LooseLanguageFiles::scan(dir.path()).unwrap();
        assert_eq!((all.file_count(), all.truncated()), (10, false));
        let few = LooseLanguageFiles::scan_with(dir.path(), Limits { files: 4, ..LIMITS }).unwrap();
        assert_eq!((few.file_count(), few.truncated()), (4, true));
        assert!(few.summary().contains("the rest is not used"));
        let shallow = tempfile::tempdir().unwrap();
        write(
            shallow.path(),
            "Content/SeriousSam2/a/b/c/d/deep.wav",
            &wav(1),
        );
        write(shallow.path(), "Content/SeriousSam2/top.wav", &wav(1));
        let cut =
            LooseLanguageFiles::scan_with(shallow.path(), Limits { depth: 2, ..LIMITS }).unwrap();
        assert_eq!((cut.file_count(), cut.truncated()), (1, true));
        let looked = LooseLanguageFiles::scan_with(
            dir.path(),
            Limits {
                entries: 3,
                ..LIMITS
            },
        )
        .unwrap();
        assert!(looked.truncated() && looked.file_count() <= 3);
    }

    #[test]
    fn the_summary_names_folders_and_counts_and_never_a_file() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "Content/SeriousSam2/Locales/rus/Game.tbl",
            b"1\nA.B=C\n",
        );
        write(
            dir.path(),
            "Content/SeriousSam2/Locales/rus/Content/SeriousSam2/Sounds/a.wav",
            &wav(1),
        );
        write(
            dir.path(),
            "Content/SeriousSam2/Movies/Ntsc/a.ogv",
            b"OggS....",
        );
        write(dir.path(), "Content/SeriousSam2/Movies/a.srt", b"1");
        write(dir.path(), "Content/SeriousSam2/Fonts/f.fnt", b"f");
        let loose = LooseLanguageFiles::scan(dir.path()).unwrap();
        assert_eq!(
            loose.groups(),
            [
                ("fonts".to_owned(), 1),
                ("locales/rus".to_owned(), 2),
                ("movies".to_owned(), 2)
            ]
        );
        assert_eq!(loose.languages(), ["rus"]);
        assert_eq!(
            loose.summary(),
            "loose language files read over the archives: 5 (fonts 1, locales/rus 2, movies 2)"
        );
    }

    #[test]
    fn the_layer_lists_and_stats_like_any_other_and_only_below_the_game_folder() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "Content/SeriousSam2/Locales/rus/Game.tbl",
            b"1\nA.B=C\n",
        );
        write(dir.path(), "Content/SeriousSam2/Sounds/a.wav", &wav(1));
        let loose = LooseLanguageFiles::scan(dir.path()).unwrap();
        let names = |dir: &str| -> Vec<(String, EntryKind)> {
            loose
                .list(&path(dir))
                .unwrap()
                .into_iter()
                .map(|e| (e.name, e.kind))
                .collect()
        };
        assert_eq!(names(""), [("content".to_owned(), EntryKind::Dir)]);
        assert_eq!(
            names("content/serioussam2"),
            [
                ("locales".to_owned(), EntryKind::Dir),
                ("sounds".to_owned(), EntryKind::Dir)
            ]
        );
        assert_eq!(
            loose
                .stat(&path("content/serioussam2/sounds/a.wav"))
                .unwrap(),
            Stat {
                kind: EntryKind::File,
                size: 16
            }
        );
        assert!(loose.stat(&path("content/serioussam2/models")).is_err());
        assert!(
            loose
                .list(&path("content/serioussam2/sounds/a.wav"))
                .is_err()
        );
        assert!(loose.read(&path("bin/x")).is_err());
        // On top of other layers it adds to a folder and does not hide the rest of it.
        let mut stack = LayeredVfs::new();
        stack.mount(
            "base",
            MemoryVfs::from_files([("content/serioussam2/sounds/b.wav", &b"RIFFb"[..])]).unwrap(),
        );
        stack.mount_soft("loose", loose);
        let listed: Vec<String> = stack
            .list(&path("content/serioussam2/sounds"))
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(listed, ["a.wav", "b.wav"]);
    }

    #[test]
    fn a_name_is_found_whatever_its_case_and_a_dot_dot_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "content/SERIOUSSAM2/Sam2.INI", b"x=1");
        let found = find_ignoring_case(dir.path(), "Content/SeriousSam2/Sam2.ini").unwrap();
        assert_eq!(fs::read(found).unwrap(), b"x=1");
        assert!(find_ignoring_case(dir.path(), "Content/SeriousSam2/Other.ini").is_none());
        assert!(
            find_ignoring_case(dir.path(), "Content/../Content/SeriousSam2/Sam2.ini").is_none()
        );
        // A folder is not a file.
        assert!(find_ignoring_case(dir.path(), "Content/SeriousSam2").is_none());
        // A mod's folder in another alphabet, asked for by its id.
        write(dir.path(), "content/Зима/Зима.ini", b"x=2");
        let found = find_ignoring_case(dir.path(), "Content/зима/зима.ini").unwrap();
        assert_eq!(fs::read(found).unwrap(), b"x=2");
        assert_eq!(
            folders_ignoring_case(&dir.path().join("content"), "зима").len(),
            1
        );
    }
}
