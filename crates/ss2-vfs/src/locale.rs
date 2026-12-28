//! The language folders of an install (`Content/SeriousSam2/Locales/<language>/`, `docs/re/localization.md`).
//!
//! Such a folder repeats the full path of the long texts it translates. With a language chosen, a read of a level or
//! model description, credits or subtitles takes the folder's file when it has one, else the base file. So does a read of a
//! font (T10-169): a pack for a language with other letters brings fonts that have them, and the original takes any file
//! of the folder first (`CStream::OpenFile_t`), these being the ones that cannot change what a level is.

use std::sync::{Arc, PoisonError, RwLock};

use ss2_core::Result;

use crate::{DirEntry, EntryKind, ReadSeek, Stat, Vfs, VfsPath};

/// Where the language folders are.
pub const LOCALES_DIR: &str = "Content/SeriousSam2/Locales";

/// The kinds of file a language folder replaces here. Nothing else is taken from it, so that a level and what a co-op
/// game compares stay the same in every language.
const TEXT_KINDS: [&str; 3] = [".dsc", ".crt", ".srt"];

/// The folder of the fonts and the pictures their letters are in; everything in it a language folder has is taken.
const FONTS_DIR: &str = "content/serioussam2/fonts/";

/// The names of the language folders of `vfs`, sorted.
pub fn locale_folders(vfs: &dyn Vfs) -> Vec<String> {
    VfsPath::new(LOCALES_DIR)
        .ok()
        .and_then(|dir| vfs.list(&dir).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|entry| entry.kind == EntryKind::Dir)
        .map(|entry| entry.name)
        .collect()
}

/// A file system whose long texts are those of the chosen language.
pub struct LocalizedVfs {
    base: Arc<dyn Vfs + Send + Sync>,
    locale: RwLock<String>,
}

impl LocalizedVfs {
    /// `base` with no language chosen: every path reads as it is.
    pub fn new(base: Arc<dyn Vfs + Send + Sync>) -> Self {
        Self {
            base,
            locale: RwLock::new(String::new()),
        }
    }

    /// The language folder read from now on; empty for none.
    pub fn set_locale(&self, locale: &str) {
        let mut chosen = self.locale.write().unwrap_or_else(PoisonError::into_inner);
        locale.clone_into(&mut chosen);
    }

    /// The language folder's copy of `path`, when it is a long text and the folder has it.
    fn translated(&self, path: &VfsPath) -> Option<VfsPath> {
        let locale = self.locale.read().unwrap_or_else(PoisonError::into_inner);
        let replaceable = TEXT_KINDS.iter().any(|kind| path.as_str().ends_with(kind))
            || path.as_str().starts_with(FONTS_DIR);
        if locale.is_empty() || !replaceable {
            return None;
        }
        let other = VfsPath::new(&format!("{LOCALES_DIR}/{locale}/{}", path.as_str())).ok()?;
        self.base
            .stat(&other)
            .is_ok_and(|stat| stat.kind == EntryKind::File)
            .then_some(other)
    }
}

impl Vfs for LocalizedVfs {
    fn stat(&self, path: &VfsPath) -> Result<Stat> {
        self.base
            .stat(self.translated(path).as_ref().unwrap_or(path))
    }

    fn open(&self, path: &VfsPath) -> Result<Box<dyn ReadSeek>> {
        self.base
            .open(self.translated(path).as_ref().unwrap_or(path))
    }

    fn list(&self, dir: &VfsPath) -> Result<Vec<DirEntry>> {
        self.base.list(dir)
    }

    fn read(&self, path: &VfsPath) -> Result<Vec<u8>> {
        self.base
            .read(self.translated(path).as_ref().unwrap_or(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MemoryVfs;

    #[test]
    fn the_long_texts_of_the_chosen_language_replace_the_base_ones() {
        let mut vfs = MemoryVfs::new();
        for (path, text) in [
            ("Content/SeriousSam2/Levels/a.dsc", "base"),
            ("Content/SeriousSam2/Levels/b.dsc", "only base"),
            ("Content/SeriousSam2/Levels/a.wld", "world"),
            (
                "Content/SeriousSam2/Locales/deu/Content/SeriousSam2/Levels/a.dsc",
                "anders",
            ),
            (
                "Content/SeriousSam2/Locales/deu/Content/SeriousSam2/Levels/a.wld",
                "never",
            ),
        ] {
            vfs.insert(path, text.as_bytes().to_vec()).unwrap();
        }
        assert_eq!(locale_folders(&vfs), ["deu"]);
        let vfs = LocalizedVfs::new(Arc::new(vfs));
        let read = |name: &str| {
            let path = VfsPath::new(&format!("Content/SeriousSam2/Levels/{name}")).unwrap();
            String::from_utf8(vfs.read(&path).unwrap()).unwrap()
        };
        assert_eq!(read("a.dsc"), "base");
        vfs.set_locale("deu");
        assert_eq!(read("a.dsc"), "anders");
        assert_eq!(read("b.dsc"), "only base");
        assert_eq!(read("a.wld"), "world");
        vfs.set_locale("");
        assert_eq!(read("a.dsc"), "base");
    }

    #[test]
    fn the_fonts_of_the_chosen_language_replace_the_base_ones() {
        let mut vfs = MemoryVfs::new();
        for (path, bytes) in [
            ("Content/SeriousSam2/Fonts/seriouszurich_hd.fnt", "latin"),
            (
                "Content/SeriousSam2/Fonts/seriouszurich_hd.tex",
                "latin atlas",
            ),
            ("Content/SeriousSam2/Fonts/seriousverdana_hd.fnt", "latin 2"),
            (
                "Content/SeriousSam2/Locales/rus/Content/SeriousSam2/Fonts/SeriousZurich_HD.fnt",
                "cyrillic",
            ),
            // A model of a language folder is not taken.
            ("Content/SeriousSam2/Models/a.mdl", "base model"),
            (
                "Content/SeriousSam2/Locales/rus/Content/SeriousSam2/Models/a.mdl",
                "other model",
            ),
        ] {
            vfs.insert(path, bytes.as_bytes().to_vec()).unwrap();
        }
        let vfs = LocalizedVfs::new(Arc::new(vfs));
        let read = |name: &str| {
            let path = VfsPath::new(name).unwrap();
            String::from_utf8(vfs.read(&path).unwrap()).unwrap()
        };
        vfs.set_locale("rus");
        assert_eq!(
            read("Content/SeriousSam2/Fonts/seriouszurich_hd.fnt"),
            "cyrillic"
        );
        assert_eq!(
            read("Content/SeriousSam2/Fonts/seriouszurich_hd.tex"),
            "latin atlas"
        );
        assert_eq!(
            read("Content/SeriousSam2/Fonts/seriousverdana_hd.fnt"),
            "latin 2"
        );
        assert_eq!(read("Content/SeriousSam2/Models/a.mdl"), "base model");
        vfs.set_locale("");
        assert_eq!(
            read("Content/SeriousSam2/Fonts/seriouszurich_hd.fnt"),
            "latin"
        );
    }
}
