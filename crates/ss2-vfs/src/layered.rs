//! [`LayeredVfs`]: a stack of [`Vfs`] layers where later mounts override earlier ones.
//!
//! This is how the game's `.gro` archives combine: base archives first, then each patch on top
//! (roadmap T02-002). Any [`Vfs`] can be a layer: an archive, a loose directory, a mod, memory.

use std::collections::BTreeMap;

use ss2_core::{Error, Result};

use crate::{DirEntry, EntryKind, ReadSeek, Stat, Vfs, VfsPath};

struct Layer {
    name: String,
    vfs: Box<dyn Vfs>,
    /// A layer of files that may be bad (T10-197): what it cannot give is read from the layers below.
    soft: bool,
}

/// Several [`Vfs`] layers presented as one. **The most recently mounted layer wins**.
///
/// - A file present in several layers comes from the topmost one.
/// - Lookup falls back to a lower layer when the path is absent. Other errors from the active
///   layers are returned to the caller.
/// - A **soft** layer ([`LayeredVfs::mount_soft`]) is one whose files may be unreadable or damaged (the loose files of an edition
///   that lie beside the archives): where it fails to give a file it has, the layers below give theirs instead.
/// - A directory is the union of that directory in every layer where it is a directory, so
///   listings merge; a name present in several layers appears once.
/// - If the topmost layer that knows a path has a **file** there, that file shadows a directory
///   of the same name in lower layers (and the directory's contents become unreachable).
/// - The root always exists, even with no layers.
/// - **Redirects** ([`LayeredVfs::set_redirects`], a mod's `ReplaceHistory.txt`): a file that has a redirect is served from the
///   redirect's target when that is a file of the stack, and from its own path when it is not.
#[derive(Default)]
pub struct LayeredVfs {
    layers: Vec<Layer>,
    redirects: BTreeMap<VfsPath, VfsPath>,
}

impl LayeredVfs {
    /// An empty stack (an empty root directory).
    pub fn new() -> Self {
        Self::default()
    }

    /// Mount `layer` on top of everything mounted so far. `name` identifies it in
    /// [`source_of`](Self::source_of) and diagnostics (for archives: the file name).
    pub fn mount(&mut self, name: impl Into<String>, layer: impl Vfs + 'static) {
        self.layers.push(Layer {
            name: name.into(),
            vfs: Box::new(layer),
            soft: false,
        });
    }

    /// [`mount`](Self::mount) for a layer that may fail (T10-197): where it has a file and cannot give it (an I/O error, a
    /// damaged file), or cannot say what it has, the layers below answer instead of the error reaching the caller. A layer
    /// that simply does not have the path is not a failure, as for any layer.
    pub fn mount_soft(&mut self, name: impl Into<String>, layer: impl Vfs + 'static) {
        self.layers.push(Layer {
            name: name.into(),
            vfs: Box::new(layer),
            soft: true,
        });
    }

    /// Serve the files of `redirects` (old path to new path) from their new path whenever that exists (T13-003: what the original
    /// does with the `ReplaceHistory.txt` of a mod, which points the game's databases at the mod's own copies). Replaces the
    /// redirects set before.
    pub fn set_redirects(&mut self, redirects: BTreeMap<VfsPath, VfsPath>) {
        self.redirects = redirects;
    }

    /// How many paths are redirected.
    pub fn redirect_count(&self) -> usize {
        self.redirects.len()
    }

    /// The path `path` is served from: its redirect's target when that is a file of the stack, else itself.
    fn effective<'a>(&'a self, path: &'a VfsPath) -> Result<&'a VfsPath> {
        let Some(target) = self.redirects.get(path) else {
            return Ok(path);
        };
        let is_file = matches!(
            self.find(target)?,
            Some((
                _,
                Stat {
                    kind: EntryKind::File,
                    ..
                }
            ))
        );
        Ok(if is_file { target } else { path })
    }

    /// Layer names from the bottom (lowest priority) to the top (wins).
    pub fn layer_names(&self) -> Vec<&str> {
        self.layers.iter().map(|l| l.name.as_str()).collect()
    }

    /// Name of the topmost layer that provides `path` (a file or a directory), if any.
    /// Returns `None` if lookup fails. Use [`Vfs::stat`] to inspect the error.
    pub fn source_of(&self, path: &VfsPath) -> Option<&str> {
        let path = self.effective(path).ok()?;
        self.find(path)
            .ok()
            .flatten()
            .map(|(layer, _)| layer.name.as_str())
    }

    /// The topmost layer that has anything at `path`, with what it has there.
    fn find(&self, path: &VfsPath) -> Result<Option<(&Layer, Stat)>> {
        Ok(self
            .find_below(path, self.layers.len())?
            .map(|(_, layer, stat)| (layer, stat)))
    }

    /// The topmost layer among the first `count` that has anything at `path`, with its index and what it has there.
    fn find_below(&self, path: &VfsPath, count: usize) -> Result<Option<(usize, &Layer, Stat)>> {
        for (index, layer) in self.layers[..count].iter().enumerate().rev() {
            match layer.vfs.stat(path) {
                Ok(stat) => return Ok(Some((index, layer, stat))),
                Err(Error::NotFound(_)) => {}
                // A soft layer that cannot say is as good as one that has nothing.
                Err(_) if layer.soft => {}
                Err(error) => return Err(error),
            }
        }
        Ok(None)
    }

    /// Run `get` on the topmost layer that has a file at `path`; when that layer is soft and fails, on the one below it, and so on.
    fn file_from<T>(
        &self,
        path: &VfsPath,
        get: impl Fn(&dyn Vfs, &VfsPath) -> Result<T>,
    ) -> Result<T> {
        let mut count = self.layers.len();
        loop {
            match self.find_below(path, count)? {
                Some((
                    index,
                    layer,
                    Stat {
                        kind: EntryKind::File,
                        ..
                    },
                )) => match get(layer.vfs.as_ref(), path) {
                    Err(_) if layer.soft => count = index,
                    other => return other,
                },
                _ => return Err(Error::NotFound(path.to_string())),
            }
        }
    }
}

impl Vfs for LayeredVfs {
    fn stat(&self, path: &VfsPath) -> Result<Stat> {
        if path.is_root() {
            return Ok(Stat {
                kind: EntryKind::Dir,
                size: 0,
            });
        }
        self.find(self.effective(path)?)?
            .map(|(_, stat)| stat)
            .ok_or_else(|| Error::NotFound(path.to_string()))
    }

    fn open(&self, path: &VfsPath) -> Result<Box<dyn ReadSeek>> {
        let path = self.effective(path)?;
        self.file_from(path, |layer, path| layer.open(path))
    }

    fn read(&self, path: &VfsPath) -> Result<Vec<u8>> {
        let path = self.effective(path)?;
        self.file_from(path, |layer, path| layer.read(path))
    }

    fn list(&self, dir: &VfsPath) -> Result<Vec<DirEntry>> {
        if !dir.is_root()
            && !matches!(
                self.find(dir)?,
                Some((
                    _,
                    Stat {
                        kind: EntryKind::Dir,
                        ..
                    }
                ))
            )
        {
            return Err(Error::NotFound(dir.to_string()));
        }
        // Topmost layer first, so the first sighting of a name decides its kind.
        let mut merged: BTreeMap<String, EntryKind> = BTreeMap::new();
        for layer in self.layers.iter().rev() {
            match layer.vfs.list(dir) {
                Ok(entries) => {
                    for e in entries {
                        merged.entry(e.name).or_insert(e.kind);
                    }
                }
                Err(Error::NotFound(_)) => {}
                Err(_) if layer.soft => {}
                Err(e) => return Err(e),
            }
        }
        Ok(merged
            .into_iter()
            .map(|(name, kind)| DirEntry { name, kind })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EntryKind, MemoryVfs};
    use ss2_core::Error;

    fn p(s: &str) -> VfsPath {
        VfsPath::new(s).unwrap()
    }

    fn mem(files: &[(&str, &str)]) -> MemoryVfs {
        MemoryVfs::from_files(files.iter().map(|(n, d)| (*n, d.as_bytes()))).unwrap()
    }

    /// T10-197: a soft layer that has a file and cannot give it leaves the answer to the layers below; a hard one does not.
    #[test]
    fn a_soft_layer_that_fails_gives_way_to_the_layers_below() {
        use std::io::Read;
        /// Says it has every file and fails to give any.
        struct Broken;
        impl Vfs for Broken {
            fn stat(&self, _: &VfsPath) -> Result<Stat> {
                Ok(Stat {
                    kind: EntryKind::File,
                    size: 3,
                })
            }
            fn open(&self, _: &VfsPath) -> Result<Box<dyn ReadSeek>> {
                Err(Error::invalid("test file", "damaged"))
            }
            fn list(&self, _: &VfsPath) -> Result<Vec<DirEntry>> {
                Err(Error::invalid("test folder", "damaged"))
            }
        }
        let mut soft = LayeredVfs::new();
        soft.mount("base", mem(&[("a.txt", "base a")]));
        soft.mount_soft("loose", Broken);
        assert_eq!(soft.read(&p("a.txt")).unwrap(), b"base a");
        let mut text = String::new();
        soft.open(&p("a.txt"))
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "base a");
        assert_eq!(
            soft.stat(&p("a.txt")).unwrap().size,
            3,
            "what the layer says it has"
        );
        assert_eq!(names(&soft, ""), [("a.txt".to_owned(), EntryKind::File)]);
        // Nothing below: the failure is the answer.
        let mut alone = LayeredVfs::new();
        alone.mount_soft("loose", Broken);
        assert!(alone.read(&p("b.txt")).is_err());
        // A hard layer reports its failure, as before.
        let mut hard = LayeredVfs::new();
        hard.mount("base", mem(&[("a.txt", "base a")]));
        hard.mount("broken", Broken);
        assert!(hard.read(&p("a.txt")).is_err());
        assert!(hard.list(&p("")).is_err());
    }

    fn names(v: &LayeredVfs, dir: &str) -> Vec<(String, EntryKind)> {
        v.list(&p(dir))
            .unwrap()
            .into_iter()
            .map(|e| (e.name, e.kind))
            .collect()
    }

    #[test]
    fn a_redirect_serves_the_new_path_when_it_exists_and_the_old_one_when_not() {
        let mut v = LayeredVfs::new();
        v.mount(
            "base",
            mem(&[
                ("db/a.ep", "base-a"),
                ("db/b.ep", "base-b"),
                ("mod/db/a.ep", "mod-a"),
            ]),
        );
        v.set_redirects(
            [
                (p("DB\\A.ep"), p("mod/db/a.ep")),
                (p("db/b.ep"), p("mod/db/b.ep")),
            ]
            .into_iter()
            .collect(),
        );
        assert_eq!(v.redirect_count(), 2);
        assert_eq!(v.read(&p("db/a.ep")).unwrap(), b"mod-a");
        assert_eq!(v.stat(&p("db/a.ep")).unwrap().size, 5);
        assert_eq!(v.source_of(&p("db/a.ep")), Some("base"));
        let mut text = String::new();
        std::io::Read::read_to_string(&mut v.open(&p("db/a.ep")).unwrap(), &mut text).unwrap();
        assert_eq!(text, "mod-a");
        // The new path is not there: the old file is served.
        assert_eq!(v.read(&p("db/b.ep")).unwrap(), b"base-b");
        // The new path itself is as it was.
        assert_eq!(v.read(&p("mod/db/a.ep")).unwrap(), b"mod-a");
        // Listings are of the paths as they are, not of what is redirected.
        assert_eq!(names(&v, "db").len(), 2);
    }

    #[test]
    fn later_layer_overrides_file_and_source_is_reported() {
        let mut v = LayeredVfs::new();
        v.mount("base", mem(&[("a.txt", "base")]));
        v.mount("patch", mem(&[("A.TXT", "patch")]));
        assert_eq!(v.read(&p("a.txt")).unwrap(), b"patch");
        assert_eq!(v.stat(&p("a.txt")).unwrap().size, 5);
        assert_eq!(v.source_of(&p("a.txt")), Some("patch"));
    }

    #[test]
    fn lower_layer_is_used_when_higher_has_no_such_file() {
        let mut v = LayeredVfs::new();
        v.mount("base", mem(&[("a.txt", "base"), ("b.txt", "b")]));
        v.mount("patch", mem(&[("a.txt", "patch")]));
        assert_eq!(v.read(&p("b.txt")).unwrap(), b"b");
        assert_eq!(v.source_of(&p("b.txt")), Some("base"));
    }

    #[test]
    fn listing_merges_layers_sorted_and_deduplicated() {
        let mut v = LayeredVfs::new();
        v.mount(
            "base",
            mem(&[("d/a.txt", "1"), ("d/c.txt", "1"), ("top.txt", "1")]),
        );
        v.mount("patch", mem(&[("d/b.txt", "2"), ("d/c.txt", "2")]));
        assert_eq!(
            names(&v, "d"),
            [
                ("a.txt".to_string(), EntryKind::File),
                ("b.txt".to_string(), EntryKind::File),
                ("c.txt".to_string(), EntryKind::File)
            ]
        );
        assert_eq!(
            names(&v, ""),
            [
                ("d".to_string(), EntryKind::Dir),
                ("top.txt".to_string(), EntryKind::File)
            ]
        );
    }

    #[test]
    fn missing_paths_are_not_found_everywhere() {
        let mut v = LayeredVfs::new();
        v.mount("base", mem(&[("a.txt", "x")]));
        assert!(matches!(v.stat(&p("nope")), Err(Error::NotFound(_))));
        assert!(matches!(v.open(&p("nope")), Err(Error::NotFound(_))));
        assert!(matches!(v.read(&p("nope")), Err(Error::NotFound(_))));
        assert!(matches!(v.list(&p("nope")), Err(Error::NotFound(_))));
        assert!(!v.exists(&p("nope")));
        assert_eq!(v.source_of(&p("nope")), None);
    }

    #[test]
    fn opening_a_directory_and_listing_a_file_are_not_found() {
        let mut v = LayeredVfs::new();
        v.mount("base", mem(&[("d/a.txt", "x")]));
        assert!(matches!(v.open(&p("d")), Err(Error::NotFound(_))));
        assert!(matches!(v.list(&p("d/a.txt")), Err(Error::NotFound(_))));
    }

    #[test]
    fn a_file_in_a_higher_layer_shadows_a_directory_below() {
        let mut v = LayeredVfs::new();
        v.mount("base", mem(&[("x/y.txt", "deep")]));
        v.mount("patch", mem(&[("x", "file now")]));
        assert_eq!(v.stat(&p("x")).unwrap().kind, EntryKind::File);
        assert!(matches!(v.list(&p("x")), Err(Error::NotFound(_))));
        assert_eq!(names(&v, ""), [("x".to_string(), EntryKind::File)]);
    }

    #[test]
    fn empty_stack_has_an_empty_root() {
        let v = LayeredVfs::new();
        assert_eq!(v.stat(&VfsPath::root()).unwrap().kind, EntryKind::Dir);
        assert!(v.list(&VfsPath::root()).unwrap().is_empty());
    }

    #[test]
    fn layer_names_are_listed_bottom_to_top() {
        let mut v = LayeredVfs::new();
        v.mount("a", MemoryVfs::new());
        v.mount("b", MemoryVfs::new());
        assert_eq!(v.layer_names(), ["a", "b"]);
    }

    #[test]
    fn streaming_open_comes_from_the_winning_layer() {
        use std::io::Read;
        let mut v = LayeredVfs::new();
        v.mount("base", mem(&[("a.txt", "base")]));
        v.mount("patch", mem(&[("a.txt", "patch")]));
        let mut s = String::new();
        v.open(&p("a.txt")).unwrap().read_to_string(&mut s).unwrap();
        assert_eq!(s, "patch");
    }
}
