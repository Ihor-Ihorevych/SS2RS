//! The two sides of a copy as traits, so that the logic runs on a plain folder, on Android's document tree and on a
//! fake in tests.

use std::io::{self, Read, Write};

use crate::error::ImportError;

/// One entry of a source folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceEntry {
    /// What the source calls it (a path below the root for a plain folder, a document id for Android): pass it back to
    /// [`SourceTree::list`] or [`SourceTree::open`].
    pub id: String,
    /// The file or folder name the player sees.
    pub name: String,
    /// Whether it is a folder.
    pub is_dir: bool,
    /// The size in bytes, when the source knows it.
    pub size: Option<u64>,
}

/// A folder tree to copy from (read only). Android's is the document tree the player picked.
pub trait SourceTree: Send + Sync {
    /// The id of the root, for [`SourceTree::list`].
    fn root(&self) -> String;

    /// A short name of the root for the screen (the folder's name).
    fn label(&self) -> String;

    /// The entries of the folder `dir` (an id from [`SourceEntry::id`] or the root).
    ///
    /// # Errors
    /// [`ImportError::Unreadable`] when the folder cannot be listed.
    fn list(&self, dir: &str) -> Result<Vec<SourceEntry>, ImportError>;

    /// Open the file `id` for reading from its start.
    ///
    /// # Errors
    /// [`ImportError::Source`] when it cannot be opened.
    fn open(&self, id: &str) -> Result<Box<dyn Read + Send>, ImportError>;
}

/// The folder the copy goes into (the game data folder of the app). Files are made under a temporary name and
/// renamed when complete, so a finished name is always a whole file.
pub trait DestTree: Send + Sync {
    /// The size of the finished file `name`, `None` when there is none.
    fn len(&self, name: &str) -> Option<u64>;

    /// Start writing `name` (a temporary file; an earlier unfinished try is replaced).
    ///
    /// # Errors
    /// What the file system says.
    fn create(&self, name: &str) -> io::Result<Box<dyn Write + Send>>;

    /// The written file is complete: make it appear under its name (replacing an older one).
    ///
    /// # Errors
    /// What the file system says.
    fn commit(&self, name: &str) -> io::Result<()>;

    /// Throw an unfinished file away.
    fn abandon(&self, name: &str);

    /// Free bytes on the storage, when it can be asked.
    fn free_space(&self) -> Option<u64>;
}
