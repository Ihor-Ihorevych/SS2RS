//! A ZIP file in the chosen folder, read as if it were the folder it was packed from (T03-156).
//!
//! The easiest way to bring 3 GB to a phone is one file. The picker gives a folder, not a file, so the ZIP is found in the folder, and its
//! list of files stands in for the tree: [`crate::plan`] and [`crate::copy`] do the rest as they do for any folder, and unpack while they
//! copy. Nothing is written but the game's files themselves.
//!
//! A ZIP that this cannot read to the end (a password, a rare way of packing, a file cut short, a storage that does not know its size) is
//! no tree at all, and the player is told to unpack it, as before.

use std::collections::{BTreeMap, VecDeque};
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex, PoisonError};

use flate2::Crc;
use flate2::read::DeflateDecoder;
use zip::{CompressionMethod, ZipArchive};

use crate::error::ImportError;
use crate::plan::{Plan, is_gro, is_zip, plan};
use crate::tree::{SourceEntry, SourceTree, skip_by_reading};

/// How much is read at a time where the list of files is.
const BLOCK: usize = 64 * 1024;
/// A gap up to this size is read through: opening the file anew at a place costs a phone more.
const READ_THROUGH: u64 = 256 * 1024;

/// A file of a source tree that can be read anywhere: a jump opens it again there.
struct Anywhere {
    source: Arc<dyn SourceTree>,
    id: String,
    len: u64,
    /// Where the next byte is asked for.
    at: u64,
    /// An open stream and where it stands.
    open: Option<(Box<dyn Read + Send>, u64)>,
}

impl Read for Anywhere {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.at >= self.len || out.is_empty() {
            return Ok(0);
        }
        let near = self
            .open
            .take()
            .filter(|(_, stands)| *stands <= self.at && self.at - *stands <= READ_THROUGH);
        let mut stream = match near {
            Some((mut stream, stands)) => {
                skip_by_reading(&mut *stream, self.at - stands)?;
                stream
            }
            None => self
                .source
                .open_at(&self.id, self.at)
                .map_err(|e| io::Error::other(e.message()))?,
        };
        let count = stream.read(out)?;
        self.at += count as u64;
        self.open = Some((stream, self.at));
        Ok(count)
    }
}

impl Seek for Anywhere {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let target = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(d) => self.len.checked_add_signed(d),
            SeekFrom::Current(d) => self.at.checked_add_signed(d),
        };
        self.at = target.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}

/// A file in the ZIP.
#[derive(Clone, Copy, Debug)]
struct Packed {
    index: usize,
    size: u64,
}

/// A path in a ZIP with more parts than this is none of the game's.
const MOST_PARTS: usize = 16;
/// How far below the top of a storage a ZIP is looked for, as discovery does for an unpacked install.
const FIND_DEPTH: usize = 3;
/// How many folders of a storage are looked into at most.
const FIND_FOLDERS: usize = 4000;

/// The first ZIP file with the game in it, anywhere near the top of a phone's `storage`, the shallowest first (T03-157). It reads many
/// folders: not for the thread that draws.
pub fn find_game_zip(storage: &Arc<dyn SourceTree>) -> Option<ZipTree> {
    let mut next = VecDeque::from([(storage.root(), 0)]);
    for _ in 0..FIND_FOLDERS {
        let (folder, depth) = next.pop_front()?;
        // A folder that cannot be read hides nothing else.
        let mut entries = storage.list(&folder).unwrap_or_default();
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        for entry in entries {
            if entry.is_dir {
                if depth < FIND_DEPTH && ss2_vfs::is_searched(&entry.name, depth) {
                    next.push_back((entry.id, depth + 1));
                }
            } else if is_zip(&entry.name)
                && let Some(tree) = ZipTree::open(storage.clone(), &entry)
                && tree.plan().is_some()
            {
                return Some(tree);
            }
        }
    }
    None
}

/// A ZIP file as a tree. Ids are the `/` paths in it, the root is the empty one.
pub struct ZipTree {
    source: Arc<dyn SourceTree>,
    id: String,
    label: String,
    list: Mutex<ZipArchive<BufReader<Anywhere>>>,
    files: BTreeMap<String, Packed>,
    /// Folder to what is directly in it: name, and the file when it is one.
    folders: BTreeMap<String, BTreeMap<String, Option<Packed>>>,
}

impl ZipTree {
    /// The ZIP `entry` of `source`. `None` when it is not one, or holds a `.gro` archive that could not be unpacked here.
    pub fn open(source: Arc<dyn SourceTree>, entry: &SourceEntry) -> Option<Self> {
        let file = Anywhere {
            source: source.clone(),
            id: entry.id.clone(),
            len: entry.size?,
            at: 0,
            open: None,
        };
        let list = ZipArchive::new(BufReader::with_capacity(BLOCK, file)).ok()?;
        let mut files = BTreeMap::new();
        let mut folders: BTreeMap<String, BTreeMap<String, Option<Packed>>> = BTreeMap::new();
        folders.insert(String::new(), BTreeMap::new());
        for index in 0..list.len() {
            let about = list.by_index_data(index).ok()?;
            // Some packers of Windows write `\`.
            let path = about.name().ok()?.replace('\\', "/");
            let (folder, path) = (path.ends_with('/'), path.trim_matches('/').to_owned());
            if path.is_empty()
                || path.split('/').any(|part| part.is_empty() || part == "..")
                || path.split('/').count() > MOST_PARTS
            {
                continue;
            }
            let readable = !about.encrypted()
                && matches!(
                    about.compression(),
                    CompressionMethod::Stored | CompressionMethod::Deflated
                );
            if !readable && !folder && is_gro(&path) {
                return None;
            }
            let packed = (!folder).then_some(Packed {
                index,
                size: about.size(),
            });
            let mut below = String::new();
            let parts: Vec<&str> = path.split('/').collect();
            for (i, part) in parts.iter().enumerate() {
                let last = i + 1 == parts.len();
                let is = if last { packed } else { None };
                let there = folders.entry(below.clone()).or_default();
                // A folder stays one, and a file named twice is its last one, as in the game's own archives.
                match there.get(*part) {
                    Some(None) => {}
                    _ => {
                        there.insert((*part).to_owned(), is);
                    }
                }
                if !below.is_empty() {
                    below.push('/');
                }
                below.push_str(part);
                if is.is_none() {
                    folders.entry(below.clone()).or_default();
                }
            }
            if let Some(packed) = packed.filter(|_| readable) {
                files.insert(path, packed);
            }
        }
        Some(Self {
            source,
            id: entry.id.clone(),
            label: entry.name.clone(),
            list: Mutex::new(list),
            files,
            folders,
        })
    }

    /// What to copy out of it. `None` when it is not the game, or when a file of the game in it could not be unpacked: better now than
    /// after 3 GB (T03-158). A mod's file does not count, a mod is left out alone.
    pub fn plan(&self) -> Option<Plan> {
        plan(self)
            .ok()
            .filter(|plan| plan.files.iter().all(|f| self.files.contains_key(&f.id)))
    }

    fn open_file(&self, id: &str) -> io::Result<Box<dyn Read + Send>> {
        let packed = self.files.get(id).ok_or(io::ErrorKind::NotFound)?;
        let (start, len, sum, deflated) = {
            let mut list = self.list.lock().unwrap_or_else(PoisonError::into_inner);
            let raw = list.by_index_raw(packed.index).map_err(io::Error::other)?;
            let start = raw.data_start().ok_or(io::ErrorKind::InvalidData)?;
            (
                start,
                raw.compressed_size(),
                raw.crc32(),
                raw.compression() == CompressionMethod::Deflated,
            )
        };
        let stream = self
            .source
            .open_at(&self.id, start)
            .map_err(|e| io::Error::other(e.message()))?
            .take(len);
        let plain: Box<dyn Read + Send> = if deflated {
            Box::new(DeflateDecoder::new(BufReader::with_capacity(BLOCK, stream)))
        } else {
            Box::new(stream)
        };
        Ok(Box::new(Checked {
            plain,
            left: packed.size,
            sum,
            read: Crc::new(),
        }))
    }
}

impl SourceTree for ZipTree {
    fn root(&self) -> String {
        String::new()
    }

    fn label(&self) -> String {
        self.label.clone()
    }

    fn list(&self, dir: &str) -> Result<Vec<SourceEntry>, ImportError> {
        let there = self
            .folders
            .get(dir)
            .ok_or_else(|| ImportError::Unreadable {
                what: dir.to_owned(),
                reason: "no such folder".into(),
            })?;
        let entry = |(name, packed): (&String, &Option<Packed>)| SourceEntry {
            id: if dir.is_empty() {
                name.clone()
            } else {
                format!("{dir}/{name}")
            },
            name: name.clone(),
            is_dir: packed.is_none(),
            size: packed.map(|p| p.size),
        };
        Ok(there.iter().map(entry).collect())
    }

    fn open(&self, id: &str) -> Result<Box<dyn Read + Send>, ImportError> {
        self.open_file(id).map_err(|e| ImportError::Source {
            file: id.rsplit('/').next().unwrap_or(id).to_owned(),
            reason: e.to_string(),
        })
    }
}

/// An unpacked file: no longer than the ZIP says, and an error at its end when the check sum is another.
struct Checked {
    plain: Box<dyn Read + Send>,
    left: u64,
    sum: u32,
    read: Crc,
}

impl Read for Checked {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        let most = usize::try_from(self.left).map_or(out.len(), |left| out.len().min(left));
        let count = if most == 0 {
            0
        } else {
            self.plain.read(&mut out[..most])?
        };
        self.left -= count as u64;
        self.read.update(&out[..count]);
        if count == 0 && self.left > 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if self.left == 0 && self.read.sum() != self.sum {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the packed file is damaged",
            ));
        }
        Ok(count)
    }
}

#[cfg(test)]
#[path = "zip_source_tests.rs"]
mod tests;
