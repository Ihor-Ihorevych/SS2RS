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

impl SourceEntry {
    /// Stands for something in a folder that the source could not name, or for the rest of a list that broke off (T03-154): whoever goes
    /// by what a folder does **not** hold must know that the list has a gap.
    #[must_use]
    pub fn unread() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            is_dir: false,
            size: None,
        }
    }

    /// Whether this is no entry but a gap ([`Self::unread`]).
    #[must_use]
    pub fn is_unread(&self) -> bool {
        self.name.is_empty()
    }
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

    /// Open the file `id` for reading from the byte `offset` on (T03-060). This one reads up to there and throws it away;
    /// a source that can jump does better.
    ///
    /// # Errors
    /// [`ImportError::Source`] when it cannot be opened, or read that far.
    fn open_at(&self, id: &str, offset: u64) -> Result<Box<dyn Read + Send>, ImportError> {
        let mut reader = self.open(id)?;
        skip_by_reading(&mut *reader, offset).map_err(|e| ImportError::Source {
            file: id.rsplit(['/', ':']).next().unwrap_or(id).into(),
            reason: e.to_string(),
        })?;
        Ok(reader)
    }
}

/// Read `count` bytes of `reader` and throw them away.
///
/// # Errors
/// What the reader says, or [`io::ErrorKind::UnexpectedEof`] when it ends before.
pub fn skip_by_reading(reader: &mut (dyn Read + Send), count: u64) -> io::Result<()> {
    if io::copy(&mut reader.take(count), &mut io::sink())? < count {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(())
}

/// The folder the copy goes into (the game data folder of the app). Files are made under a temporary name and
/// renamed when complete, so a finished name is always a whole file. An unfinished one is kept for the next try, unless
/// it is thrown away.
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

    /// The size of what an earlier try left of `name` unfinished, `None` when there is none (T03-060).
    fn part_len(&self, name: &str) -> Option<u64>;

    /// Read what is there of the unfinished `name`, from the byte `offset` on.
    ///
    /// # Errors
    /// What the file system says.
    fn read_part(&self, name: &str, offset: u64) -> io::Result<Box<dyn Read + Send>>;

    /// Go on writing the unfinished `name` at its end.
    ///
    /// # Errors
    /// What the file system says.
    fn append(&self, name: &str) -> io::Result<Box<dyn Write + Send>>;

    /// Take away the finished file `name` and any unfinished piece of it (T03-061: a mod that could not be copied whole is not left
    /// half there, because the engine mounts what it finds). A file that is not there is no error.
    fn remove(&self, name: &str);

    /// Free bytes on the storage, when it can be asked.
    fn free_space(&self) -> Option<u64>;

    /// Whether an earlier try left a copy that was begun and is not known to be whole (T03-150): the mark of an unfinished copy, or a
    /// piece. A destination that cannot tell says yes, which keeps [`crate::leftovers`] from taking anything away.
    fn unfinished(&self) -> bool {
        true
    }

    /// The finished files of the folder, each as its `/` path below it, in the places an import writes to and nowhere else: the files
    /// directly in the folder, in `Content`, in each folder directly below `Content`, and everywhere below `Content/SeriousSam2`.
    /// Links are neither listed nor followed. `None` when the folder cannot be listed in full or is larger than the walk allows
    /// (T03-150): the caller then takes nothing away.
    fn list_files(&self) -> Option<Vec<String>> {
        None
    }

    /// Take away the folder `name` when nothing is in it (T03-150: the folder of a mod that was taken away). Anything else is left.
    fn remove_folder(&self, _name: &str) {}
}
