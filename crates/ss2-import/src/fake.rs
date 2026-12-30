//! In-memory trees for tests (here and in the app): a source built from paths, and a destination that can run out of
//! space or fail on a chosen file. Files are made of a repeating pattern, so a copy can be compared byte for byte.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read, Write};
use std::sync::{Arc, Mutex};

use crate::error::ImportError;
use crate::tree::{DestTree, SourceEntry, SourceTree};

/// The `i`-th byte of a fake file called `name`.
pub fn pattern_byte(name: &str, i: u64) -> u8 {
    ((i + name.len() as u64) % 251) as u8
}

/// The whole content of a fake file.
pub fn pattern(name: &str, size: u64) -> Vec<u8> {
    (0..size).map(|i| pattern_byte(name, i)).collect()
}

#[derive(Clone, Debug)]
struct Node {
    is_dir: bool,
    size: u64,
    /// The size announced in a listing, when it differs from the content (a source that lies).
    announced: Option<u64>,
    /// Reading fails after this many bytes.
    fail_after: Option<u64>,
    /// Opening fails.
    fail_open: bool,
    /// Opening anywhere but at the start fails.
    fail_open_at: bool,
    /// The real content, for a file whose bytes are read by the plan (a descriptor), instead of the pattern.
    content: Option<Vec<u8>>,
}

/// A fake source folder.
#[derive(Clone, Debug)]
pub struct FakeSource {
    label: String,
    /// id (a path below the root) to node; the root is the empty id.
    nodes: BTreeMap<String, Node>,
    /// Listed names that are not real paths (hostile names): parent id, name, size.
    raw: Vec<(String, String, u64)>,
    /// Folders that cannot be listed.
    unlistable: BTreeSet<String>,
}

impl FakeSource {
    /// An empty folder called `label`.
    pub fn new(label: &str) -> Self {
        let mut nodes = BTreeMap::new();
        nodes.insert(
            String::new(),
            Node {
                is_dir: true,
                size: 0,
                announced: None,
                fail_after: None,
                fail_open: false,
                fail_open_at: false,
                content: None,
            },
        );
        Self {
            label: label.into(),
            nodes,
            raw: Vec::new(),
            unlistable: BTreeSet::new(),
        }
    }

    /// Add a file `path` (slash separated; the folders are made) of `size` bytes.
    pub fn file(&mut self, path: &str, size: u64) -> &mut Self {
        let mut at = String::new();
        let parts: Vec<&str> = path.split('/').collect();
        for (i, part) in parts.iter().enumerate() {
            if !at.is_empty() {
                at.push('/');
            }
            at.push_str(part);
            let last = i + 1 == parts.len();
            self.nodes.entry(at.clone()).or_insert(Node {
                is_dir: !last,
                size: if last { size } else { 0 },
                announced: None,
                fail_after: None,
                fail_open: false,
                fail_open_at: false,
                content: None,
            });
        }
        self
    }

    /// Add a file `path` with this very content (a small descriptor the plan reads), not the pattern.
    pub fn text_file(&mut self, path: &str, content: &str) -> &mut Self {
        self.file(path, content.len() as u64);
        if let Some(n) = self.nodes.get_mut(path) {
            n.content = Some(content.as_bytes().to_vec());
        }
        self
    }

    /// Make the listing announce `announced` bytes for the file `path` whatever its content.
    pub fn announce(&mut self, path: &str, announced: u64) -> &mut Self {
        if let Some(n) = self.nodes.get_mut(path) {
            n.announced = Some(announced);
        }
        self
    }

    /// Make reading `path` fail after `bytes` bytes.
    pub fn fail_reading(&mut self, path: &str, bytes: u64) -> &mut Self {
        if let Some(n) = self.nodes.get_mut(path) {
            n.fail_after = Some(bytes);
        }
        self
    }

    /// Make opening `path` fail.
    pub fn fail_opening(&mut self, path: &str) -> &mut Self {
        if let Some(n) = self.nodes.get_mut(path) {
            n.fail_open = true;
        }
        self
    }

    /// Make opening `path` anywhere but at its start fail.
    pub fn fail_opening_inside(&mut self, path: &str) -> &mut Self {
        if let Some(n) = self.nodes.get_mut(path) {
            n.fail_open_at = true;
        }
        self
    }

    /// Make listing the folder `path` fail.
    pub fn fail_listing(&mut self, path: &str) -> &mut Self {
        self.unlistable.insert(path.into());
        self
    }

    /// Add the folder `path` (whose parents are there or are added) with nothing in it.
    pub fn empty_folder(&mut self, path: &str) -> &mut Self {
        let inside = format!("{path}/x");
        self.file(&inside, 1);
        self.nodes.remove(&inside);
        self
    }

    /// List a file called `name` (no real path) in the folder `parent`.
    pub fn raw_entry(&mut self, parent: &str, name: &str, size: u64) -> &mut Self {
        self.raw.push((parent.into(), name.into(), size));
        self
    }
}

struct PatternReader {
    name: String,
    at: u64,
    size: u64,
    fail_after: Option<u64>,
}

impl Read for PatternReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.fail_after.is_some_and(|f| self.at >= f) {
            return Err(io::Error::other("the card was removed"));
        }
        let end = self.fail_after.map_or(self.size, |f| f.min(self.size));
        let n = end
            .saturating_sub(self.at)
            .min(buf.len() as u64)
            .min(7 * 1024) as usize;
        for (k, b) in buf.iter_mut().take(n).enumerate() {
            *b = pattern_byte(&self.name, self.at + k as u64);
        }
        self.at += n as u64;
        Ok(n)
    }
}

fn leaf(id: &str) -> &str {
    id.rsplit('/').next().unwrap_or(id)
}

impl SourceTree for FakeSource {
    fn root(&self) -> String {
        String::new()
    }

    fn label(&self) -> String {
        self.label.clone()
    }

    fn list(&self, dir: &str) -> Result<Vec<SourceEntry>, ImportError> {
        if self.unlistable.contains(dir) {
            return Err(ImportError::Unreadable {
                what: dir.into(),
                reason: "permission denied".into(),
            });
        }
        let prefix = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        let mut out: Vec<SourceEntry> = self
            .nodes
            .iter()
            .filter(|(id, _)| {
                id.strip_prefix(&prefix)
                    .is_some_and(|rest| !rest.is_empty() && !rest.contains('/'))
            })
            .map(|(id, n)| SourceEntry {
                id: id.clone(),
                name: leaf(id).into(),
                is_dir: n.is_dir,
                size: (!n.is_dir).then(|| n.announced.unwrap_or(n.size)),
            })
            .collect();
        for (parent, name, size) in &self.raw {
            if parent == dir {
                out.push(SourceEntry {
                    id: format!("raw:{name}"),
                    name: name.clone(),
                    is_dir: false,
                    size: Some(*size),
                });
            }
        }
        Ok(out)
    }

    fn open(&self, id: &str) -> Result<Box<dyn Read + Send>, ImportError> {
        let node = self
            .nodes
            .get(id)
            .filter(|n| !n.is_dir)
            .ok_or_else(|| ImportError::Source {
                file: leaf(id).into(),
                reason: "no such file".into(),
            })?;
        if node.fail_open {
            return Err(ImportError::Source {
                file: leaf(id).into(),
                reason: "permission denied".into(),
            });
        }
        if let Some(content) = &node.content {
            return Ok(Box::new(io::Cursor::new(content.clone())));
        }
        Ok(Box::new(PatternReader {
            name: leaf(id).into(),
            at: 0,
            size: node.size,
            fail_after: node.fail_after,
        }))
    }

    fn open_at(&self, id: &str, offset: u64) -> Result<Box<dyn Read + Send>, ImportError> {
        let node = self.nodes.get(id);
        if node.is_some_and(|n| n.fail_open_at) {
            return Err(ImportError::Source {
                file: leaf(id).into(),
                reason: "this stream cannot jump".into(),
            });
        }
        self.open(id)?;
        Ok(Box::new(PatternReader {
            name: leaf(id).into(),
            at: offset,
            size: node.map_or(0, |n| n.size),
            fail_after: node.and_then(|n| n.fail_after),
        }))
    }
}

#[derive(Default)]
struct DestState {
    done: BTreeMap<String, Vec<u8>>,
    parts: BTreeMap<String, Vec<u8>>,
    free: Option<u64>,
    /// Writing fails (storage full) once this many bytes were written in all.
    full_after: Option<u64>,
    written: u64,
    /// Names that were created, in order (a resumed copy does not create the finished ones again).
    created: Vec<String>,
    /// Names whose unfinished piece was gone on with, in order.
    appended: Vec<String>,
    commit_fails: BTreeSet<String>,
    /// The mark of an unfinished copy is there.
    marked: bool,
    /// The folder cannot be listed.
    unlistable: bool,
    /// The folders that were asked to go when empty.
    folders_removed: Vec<String>,
}

/// A fake destination.
#[derive(Clone, Default)]
pub struct FakeDest {
    state: Arc<Mutex<DestState>>,
}

impl FakeDest {
    /// An empty destination with unknown free space.
    pub fn new() -> Self {
        Self::default()
    }

    /// Report this much free space.
    pub fn with_free(self, free: u64) -> Self {
        self.state.lock().unwrap().free = Some(free);
        self
    }

    /// The storage fills up once `bytes` bytes were written in all.
    pub fn full_after(self, bytes: u64) -> Self {
        self.state.lock().unwrap().full_after = Some(bytes);
        self
    }

    /// Make the final rename of `name` fail.
    pub fn fail_commit(self, name: &str) -> Self {
        self.state.lock().unwrap().commit_fails.insert(name.into());
        self
    }

    /// The mark of an unfinished copy is there (an earlier try that was cut off, before it left a piece).
    pub fn with_mark(self) -> Self {
        self.state.lock().unwrap().marked = true;
        self
    }

    /// The folder cannot be listed in full.
    pub fn unlistable(self) -> Self {
        self.state.lock().unwrap().unlistable = true;
        self
    }

    /// The folders that were asked to go when empty, in order.
    pub fn folders_removed(&self) -> Vec<String> {
        self.state.lock().unwrap().folders_removed.clone()
    }

    /// Put a finished file there already (an earlier try).
    pub fn with_file(self, name: &str, content: Vec<u8>) -> Self {
        self.state.lock().unwrap().done.insert(name.into(), content);
        self
    }

    /// Put an unfinished file there (an earlier try that was cut off).
    pub fn with_part(self, name: &str, content: Vec<u8>) -> Self {
        self.state
            .lock()
            .unwrap()
            .parts
            .insert(name.into(), content);
        self
    }

    /// The finished file `name`.
    pub fn file(&self, name: &str) -> Option<Vec<u8>> {
        self.state.lock().unwrap().done.get(name).cloned()
    }

    /// The names of all finished files.
    pub fn names(&self) -> Vec<String> {
        self.state.lock().unwrap().done.keys().cloned().collect()
    }

    /// The names of unfinished files.
    pub fn parts(&self) -> Vec<String> {
        self.state.lock().unwrap().parts.keys().cloned().collect()
    }

    /// What there is of the unfinished file `name`.
    pub fn part(&self, name: &str) -> Option<Vec<u8>> {
        self.state.lock().unwrap().parts.get(name).cloned()
    }

    /// The names that were created, in order.
    pub fn created(&self) -> Vec<String> {
        self.state.lock().unwrap().created.clone()
    }

    /// The names whose unfinished piece was gone on with, in order.
    pub fn appended(&self) -> Vec<String> {
        self.state.lock().unwrap().appended.clone()
    }
}

struct PartWriter {
    state: Arc<Mutex<DestState>>,
    name: String,
}

impl Write for PartWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut s = self.state.lock().unwrap();
        if let Some(limit) = s.full_after
            && s.written + buf.len() as u64 > limit
        {
            return Err(io::Error::from(io::ErrorKind::StorageFull));
        }
        s.written += buf.len() as u64;
        s.parts
            .get_mut(&self.name)
            .expect("part exists")
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl DestTree for FakeDest {
    fn len(&self, name: &str) -> Option<u64> {
        self.state
            .lock()
            .unwrap()
            .done
            .get(name)
            .map(|c| c.len() as u64)
    }

    fn create(&self, name: &str) -> io::Result<Box<dyn Write + Send>> {
        let mut s = self.state.lock().unwrap();
        s.parts.insert(name.into(), Vec::new());
        s.created.push(name.into());
        drop(s);
        Ok(Box::new(PartWriter {
            state: self.state.clone(),
            name: name.into(),
        }))
    }

    fn commit(&self, name: &str) -> io::Result<()> {
        let mut s = self.state.lock().unwrap();
        if s.commit_fails.contains(name) {
            return Err(io::Error::other("rename failed"));
        }
        let part = s
            .parts
            .remove(name)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        s.done.insert(name.into(), part);
        Ok(())
    }

    fn abandon(&self, name: &str) {
        self.state.lock().unwrap().parts.remove(name);
    }

    fn part_len(&self, name: &str) -> Option<u64> {
        self.part(name).map(|p| p.len() as u64)
    }

    fn read_part(&self, name: &str, offset: u64) -> io::Result<Box<dyn Read + Send>> {
        let part = self
            .part(name)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        let from = (offset as usize).min(part.len());
        Ok(Box::new(io::Cursor::new(part[from..].to_vec())))
    }

    fn append(&self, name: &str) -> io::Result<Box<dyn Write + Send>> {
        let mut s = self.state.lock().unwrap();
        if !s.parts.contains_key(name) {
            return Err(io::ErrorKind::NotFound.into());
        }
        s.appended.push(name.into());
        drop(s);
        Ok(Box::new(PartWriter {
            state: self.state.clone(),
            name: name.into(),
        }))
    }

    fn remove(&self, name: &str) {
        let mut s = self.state.lock().unwrap();
        s.done.remove(name);
        s.parts.remove(name);
    }

    fn free_space(&self) -> Option<u64> {
        self.state.lock().unwrap().free
    }

    fn unfinished(&self) -> bool {
        let s = self.state.lock().unwrap();
        s.marked || !s.parts.is_empty()
    }

    fn list_files(&self) -> Option<Vec<String>> {
        let s = self.state.lock().unwrap();
        (!s.unlistable).then(|| s.done.keys().cloned().collect())
    }

    fn remove_folder(&self, name: &str) {
        self.state.lock().unwrap().folders_removed.push(name.into());
    }
}
