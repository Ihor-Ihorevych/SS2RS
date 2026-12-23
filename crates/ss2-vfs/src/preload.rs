//! The `.preload` list of a level (roadmap T02-028, `docs/re/misc-types.md`): `<world>.wld.preload` next to the world,
//! one `<number>:<path>` per line, in load order. Lines `-1:` part the list into groups.
//!
//! The list is a hint for loading, not a dependency map, so the reader never fails: a line it cannot use is left out.

use crate::{Vfs, VfsPath};

/// One file the list names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreloadEntry {
    /// The install path, normalized.
    pub path: VfsPath,
    /// The number before the colon. The file's size for `.wav`; for most other types it is not, so it is a hint only.
    pub number: i64,
    /// How many separator lines stand before this one.
    pub group: usize,
}

/// The list of the level whose world file is `wld`.
pub fn preload_path(wld: &VfsPath) -> Option<VfsPath> {
    VfsPath::new(&format!("{}.preload", wld.as_str())).ok()
}

/// The entries of a list: UTF-8 with or without a BOM (Latin-1 when it is not UTF-8), CR LF or LF.
pub fn parse_preload(bytes: &[u8]) -> Vec<PreloadEntry> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    };
    let mut group = 0;
    let mut out = Vec::new();
    for line in text.lines() {
        let Some((number, path)) = line.split_once(':') else {
            continue;
        };
        let path = path.trim();
        if path.is_empty() {
            group += 1;
            continue;
        }
        let (Ok(number), Ok(path)) = (number.trim().parse(), VfsPath::new(path)) else {
            continue;
        };
        if !path.is_root() {
            out.push(PreloadEntry {
                path,
                number,
                group,
            });
        }
    }
    out
}

/// The list of the level whose world file is `wld`; empty when the level has none or it cannot be read.
pub fn read_preload(vfs: &dyn Vfs, wld: &VfsPath) -> Vec<PreloadEntry> {
    preload_path(wld)
        .and_then(|path| vfs.read(&path).ok())
        .map(|bytes| parse_preload(&bytes))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::MemoryVfs;

    fn path(s: &str) -> VfsPath {
        VfsPath::new(s).unwrap()
    }

    #[test]
    fn lines_give_paths_numbers_and_groups() {
        let list = parse_preload(
            b"\xef\xbb\xbf158491:Content/Fonts/A.fnt\r\n-1:\r\n12:Content\\Sounds\\B.wav\nno colon\nx:Content/C.tex\n7:../up\n",
        );
        assert_eq!(
            list,
            [
                PreloadEntry {
                    path: path("content/fonts/a.fnt"),
                    number: 158_491,
                    group: 0,
                },
                PreloadEntry {
                    path: path("content/sounds/b.wav"),
                    number: 12,
                    group: 1,
                },
            ]
        );
    }

    #[test]
    fn a_latin_1_name_is_kept() {
        let list = parse_preload(b"3:Content/Caf\xe9.tex");
        assert_eq!(list[0].path, path("content/caf\u{e9}.tex"));
    }

    #[test]
    fn the_list_is_read_from_beside_the_world() {
        let vfs =
            MemoryVfs::from_files([("levels/a.wld.preload", &b"1:content/x.tex"[..])]).unwrap();
        assert_eq!(read_preload(&vfs, &path("Levels/A.wld")).len(), 1);
        assert!(read_preload(&vfs, &path("levels/b.wld")).is_empty());
    }

    proptest! {
        #[test]
        fn garbage_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..2048)) {
            let lines = bytes.split(|&b| b == b'\n').count();
            prop_assert!(parse_preload(&bytes).len() <= lines);
        }

        #[test]
        fn list_like_garbage_never_panics(text in "(\\PC{0,8}:\\PC{0,40}\r?\n){0,30}") {
            for entry in parse_preload(text.as_bytes()) {
                prop_assert!(!entry.path.is_root());
            }
        }
    }
}
