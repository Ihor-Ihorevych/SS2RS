//! What can go wrong while importing, in words a player can act on.

use std::fmt;

/// Why an import step failed. Every variant has a plain-language [`message`](ImportError::message) and a
/// [`hint`](ImportError::hint) that says what to do about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportError {
    /// A folder of the source could not be listed (the picker's grant ended, the card was removed, ...).
    Unreadable {
        /// The folder, as the source names it.
        what: String,
        /// What the system said.
        reason: String,
    },
    /// The chosen folder holds no `.gro` archive, here or one or two levels below.
    NoArchives,
    /// The chosen folder holds no `.gro` archive but a packed copy of the game that cannot be read here: a rar or 7z file, or a zip file
    /// that is not whole, has a password or is packed in a rare way ([`crate::zip_source`]). The player has to unpack it.
    PackedCopy {
        /// The name of the packed file.
        name: String,
    },
    /// There are `.gro` archives, but not `All_PC_01.gro`, which every install of the game has.
    NotThisGame {
        /// How many `.gro` files were seen.
        archives: usize,
    },
    /// The device has less free space than the files that still have to be copied.
    NotEnoughSpace {
        /// Bytes still to copy.
        needed: u64,
        /// Bytes free.
        free: u64,
    },
    /// A file of the source could not be read.
    Source {
        /// The file name.
        file: String,
        /// What the system said.
        reason: String,
    },
    /// A file of the copy could not be written (a full storage is [`ImportError::NotEnoughSpace`]-like and says so).
    Dest {
        /// The file name.
        file: String,
        /// What the system said.
        reason: String,
        /// Whether the storage is full.
        storage_full: bool,
    },
    /// The source ended before (or went on after) the size it announced.
    SizeMismatch {
        /// The file name.
        file: String,
        /// The announced size.
        expected: u64,
        /// What was read.
        got: u64,
    },
    /// A file name that could escape the destination folder or is empty.
    UnsafeName(String),
    /// The player cancelled.
    Cancelled,
    /// The worker thread could not run.
    Worker(String),
}

impl ImportError {
    /// One sentence for the player.
    pub fn message(&self) -> String {
        match self {
            Self::Unreadable { what, reason } => {
                format!("The folder could not be read ({what}: {reason}).")
            }
            Self::NoArchives => {
                "No Serious Sam 2 archives (.gro files) were found in that folder.".into()
            }
            Self::PackedCopy { name } => format!(
                "This folder holds a packed copy ({}). Unpack it first with a file manager, then choose the unpacked folder.",
                shorten(name, 60)
            ),
            Self::NotThisGame { archives } => format!(
                "That folder has {archives} .gro archive(s) but not All_PC_01.gro, so it does not look like Serious Sam 2."
            ),
            Self::NotEnoughSpace { needed, free } => format!(
                "Not enough free storage: {} are needed and {} are free.",
                crate::progress::format_bytes(*needed),
                crate::progress::format_bytes(*free)
            ),
            Self::Source { file, reason } => format!("Reading {file} failed: {reason}."),
            Self::Dest {
                file,
                reason,
                storage_full: true,
            } => format!("The storage is full while writing {file} ({reason})."),
            Self::Dest { file, reason, .. } => format!("Writing {file} failed: {reason}."),
            Self::SizeMismatch {
                file,
                expected,
                got,
            } => format!(
                "{file} was cut short or changed while it was copied ({got} of {expected} bytes)."
            ),
            Self::UnsafeName(name) => format!("The file name \"{name}\" cannot be copied safely."),
            Self::Cancelled => "The copy was cancelled.".into(),
            Self::Worker(reason) => format!("The copy could not start: {reason}."),
        }
    }

    /// What the player can do about it.
    pub fn hint(&self) -> &'static str {
        match self {
            Self::Unreadable { .. } | Self::Source { .. } | Self::SizeMismatch { .. } => {
                "Check that the folder and its storage are still there, then try again: files that are already copied are kept."
            }
            Self::NoArchives | Self::NotThisGame { .. } => {
                "Choose the folder of your own Serious Sam 2 install: the one that holds All_PC_01.gro."
            }
            Self::PackedCopy { .. } => {
                "The game is read from its unpacked folder, the one that holds All_PC_01.gro."
            }
            Self::NotEnoughSpace { .. }
            | Self::Dest {
                storage_full: true, ..
            } => "Free some storage, then try again: files that are already copied are kept.",
            Self::Dest { .. } => "Try again; if it keeps failing, restart the app.",
            Self::UnsafeName(_) => {
                "The folder holds a file the game does not know; choose the install folder itself."
            }
            Self::Cancelled => "Start again to continue: files that are already copied are kept.",
            Self::Worker(_) => "Restart the app and try again.",
        }
    }
}

/// `name` cut in the middle to at most `max` characters.
fn shorten(name: &str, max: usize) -> String {
    let n = name.chars().count();
    if n <= max {
        return name.to_owned();
    }
    let keep = max.saturating_sub(3);
    let head: String = name.chars().take(keep.div_ceil(2)).collect();
    let tail: String = name.chars().skip(n - keep / 2).collect();
    format!("{head}...{tail}")
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for ImportError {}
