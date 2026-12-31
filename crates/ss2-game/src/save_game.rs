//! A saved game: what a file holds and how it is written (T10-045).
//!
//! The format is our own; saves of the original are not read. A file is the magic `SS2RSAVE`,
//! then a gzip stream (its checksum catches damage) of the [`SaveInfo`], the player's weapons and
//! the session's state ([`PlaySession::save_state`]).

use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};

use crate::campaign::PlayerCarry;
use crate::difficulty::Difficulty;
use crate::play::{FrozenState, PlaySession, ReadState, StateError};
use crate::weapon_switch::PlayerWeapons;

const MAGIC: &[u8; 8] = b"SS2RSAVE";

/// The layout a save is written in (T08-022c). **Raise it when a change to what a save holds cannot be read by the
/// build before it** (a field or variant renamed, removed or retyped, a meaning changed): a newer save is then
/// refused by an older build with "made by a newer version" instead of being misread. A field that is only added
/// needs nothing (`docs/SAVES.md`, "When you change a saved type").
pub const FORMAT: u32 = 1;
/// The oldest layout this build still reads. Raise it to [`FORMAT`] together with it when an older save cannot be
/// read any more; such a save is refused with "made by an older version".
pub const OLDEST_FORMAT: u32 = 0;
/// The version of the game that writes saves.
const BUILD: &str = env!("CARGO_PKG_VERSION");
/// The largest state a save may unpack to: far above a level's, so that a damaged file cannot
/// make the reader allocate without bound.
const MAX_UNPACKED: u64 = 256 * 1024 * 1024;

/// What a save says about itself.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SaveInfo {
    /// The layout the file was written in ([`FORMAT`]); 0 in a save from before the layout was stamped.
    #[serde(default = "unstamped")]
    pub format: u32,
    /// The version of the game that wrote the file (empty in a save from before it was stamped).
    #[serde(default)]
    pub build: String,
    /// The level's id, what `--level` takes.
    pub level_id: String,
    /// The level's name for the player.
    pub level_name: String,
    /// The name the player gave the save (T10-093); empty for a save that has none (the quick save, the
    /// autosave, a save of an older build), which the lists name by its file.
    pub name: String,
    /// What the player carried out of the level before (T09-578), in the save of a level that is
    /// still to be started: such a save has no state, and loading it starts `level_id` as the
    /// level change does. `None` for a save of a game in progress.
    pub carry: Option<PlayerCarry>,
    /// The difficulty of the game (T09-583): a save of a level still to be started has no state to
    /// hold it. `None` in a save of an older build.
    pub difficulty: Option<Difficulty>,
    /// T08-022c: what the other players of a co-op game held, by the name each goes by: a player who joins the loaded
    /// game under that name gets it back. Empty in a game played alone and in a save of an older build.
    pub team: Vec<(String, PlayerCarry)>,
    /// How far the game was, for the lists (T10-053). `None` in a save of a level still to be started and in one of
    /// an older build.
    pub progress: Option<SaveProgress>,
    /// The ids of the mods the game was played with, in load order (T13-001b); empty for the plain game and for a save of an older
    /// build. A load with other mods than these can say so instead of mixing the games up silently.
    pub mods: Vec<String>,
    /// T10-155: the whole playing time and the high score over all levels when the save was made;
    /// `None` in a save of an older build, whose lists show the save's own.
    pub totals: Option<SaveTotals>,
    /// The pieces of broken models in the air or lying, at most as many as the options keep; empty in a save of an
    /// older build.
    pub debris: Vec<crate::debris::Piece>,
    /// The lines of a conversation that were being said or waited to be (T09-875), in order: a load says them again
    /// from the line that was on, so that the rest of a briefing is not lost with the game. Empty in a save of an
    /// older build and when nobody was talking.
    pub spoken: Vec<crate::entities::ScriptMessage>,
    /// Whether the level was picked on its own ("Custom Level") and is no part of the campaign (T09-920). `None` in a save of
    /// an older build and in one of a co-op host.
    pub custom: Option<bool>,
}

/// What a header without the stamp says its layout is.
fn unstamped() -> u32 {
    0
}

impl Default for SaveInfo {
    /// An empty header, stamped as this build writes it.
    fn default() -> Self {
        Self {
            format: FORMAT,
            build: BUILD.to_string(),
            level_id: String::new(),
            level_name: String::new(),
            name: String::new(),
            carry: None,
            team: Vec::new(),
            difficulty: None,
            progress: None,
            mods: Vec::new(),
            totals: None,
            debris: Vec::new(),
            spoken: Vec::new(),
            custom: None,
        }
    }
}

/// Only the stamp of a header, read from a header whose other parts this build does not know.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Stamp {
    format: u32,
    build: String,
}

/// Whether `build` is a version of the game later than this one's (dotted numbers, a suffix such as `-beta` ignored).
fn build_is_newer(build: &str) -> bool {
    let numbers = |text: &str| -> Vec<u64> {
        text.split('-')
            .next()
            .unwrap_or("")
            .split('.')
            .map_while(|part| part.parse().ok())
            .collect()
    };
    numbers(build) > numbers(BUILD)
}

/// Why a save written in `format` by the version `build` cannot be read: it is of a newer game, or of an older one, or
/// (the same layout and version) there is no telling.
fn refusal(format: u32, build: &str) -> SaveGameError {
    if format > FORMAT || (format == FORMAT && build_is_newer(build)) {
        SaveGameError::Newer
    } else if format < FORMAT || build != BUILD {
        SaveGameError::Older
    } else {
        SaveGameError::Unreadable
    }
}

/// A playing time and a score: of one level, or over all of them (T10-155).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SaveTotals {
    /// Seconds played.
    pub seconds: u32,
    /// The score.
    pub score: i64,
}

/// How far the game of a save was: what the original's lists show of the highlighted save.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SaveProgress {
    /// The score.
    pub score: i64,
    /// Enemies killed in the level, and how many it has.
    pub kills: [u32; 2],
    /// Secrets found in the level, and how many it has.
    pub secrets: [u32; 2],
    /// Seconds played in the level.
    pub seconds: u32,
}

impl SaveProgress {
    /// How far `session` is.
    #[must_use]
    pub fn of(session: &PlaySession) -> Self {
        let level = session.level_statistics(0);
        Self {
            score: level.score,
            kills: [level.kills, level.kills_total],
            secrets: [level.secrets, level.secrets_total],
            seconds: level.playing_seconds,
        }
    }
}

impl SaveInfo {
    /// What the file at `path` says of itself, without reading the state after it (for a list of saves).
    ///
    /// # Errors
    /// When the file cannot be read or is not a save.
    pub fn read(path: &Path) -> Result<Self, SaveGameError> {
        Self::read_from(File::open(path)?)
    }

    /// [`Self::read`] of the file a load of `path` would take ([`SaveGame::read_or_backup`]): its backup when it is damaged.
    ///
    /// # Errors
    /// What is wrong with the file at `path`, when the backup does not help either.
    pub fn read_or_backup(path: &Path) -> Result<Self, SaveGameError> {
        Self::read(path).or_else(|e| {
            // A head that makes no sense is damage too when the file's checksum is wrong.
            let damaged =
                e.is_damage() || (matches!(e, SaveGameError::Unreadable) && !is_whole(path));
            if !damaged {
                return Err(e);
            }
            Self::read(&backup_path(path)).map_err(|_| SaveGameError::Damaged)
        })
    }

    /// [`Self::read`] of an open file: it takes no more of it than the first value needs.
    fn read_from(mut file: impl Read) -> Result<Self, SaveGameError> {
        use rmp_serde::decode::Error as Decode;
        let mut magic = [0u8; MAGIC.len()];
        file.read_exact(&mut magic).map_err(|e| match e.kind() {
            ErrorKind::UnexpectedEof => SaveGameError::Damaged,
            _ => SaveGameError::Io(e),
        })?;
        if &magic != MAGIC {
            return Err(SaveGameError::NotASave);
        }
        rmp_serde::decode::from_read(GzDecoder::new(file)).map_err(|e| match e {
            // The stream broke off or does not unpack.
            Decode::InvalidMarkerRead(_) | Decode::InvalidDataRead(_) => SaveGameError::Damaged,
            // A header of a build this one cannot place: the load of the whole file says more.
            _ => SaveGameError::Unreadable,
        })
    }

    /// Whether this build reads a file of the layout this header says (the lists show a header either way).
    ///
    /// # Errors
    /// [`SaveGameError::Newer`] or [`SaveGameError::Older`].
    #[allow(clippy::absurd_extreme_comparisons)] // `OLDEST_FORMAT` is 0 until a layout is dropped
    pub fn check_format(&self) -> Result<(), SaveGameError> {
        if self.format > FORMAT || self.format < OLDEST_FORMAT {
            return Err(refusal(self.format, &self.build));
        }
        Ok(())
    }
}

/// What the system said, in words for the player.
fn io_text(error: &std::io::Error) -> String {
    match error.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => "the disk is full".to_string(),
        ErrorKind::PermissionDenied => "the system denied access to the save file".to_string(),
        ErrorKind::ReadOnlyFilesystem => "the save folder is read-only".to_string(),
        _ => error.to_string(),
    }
}

/// Why a save could not be written or read. The texts are shown to the player.
#[derive(Debug, thiserror::Error)]
pub enum SaveGameError {
    /// The file could not be read or written.
    #[error("{}", io_text(.0))]
    Io(#[from] std::io::Error),
    /// The file is not a saved game.
    #[error("not a saved game")]
    NotASave,
    /// The file is a save, but it is cut off or its checksum does not match.
    #[error("the saved game is damaged")]
    Damaged,
    /// The state in it cannot be written or read back.
    #[error(transparent)]
    State(#[from] StateError),
    /// A later version of the game wrote it, in a layout this one does not know (T08-022c).
    #[error("this save was made by a newer version of the game")]
    Newer,
    /// An older version wrote it, and this one can no longer read what that wrote.
    #[error("this save was made by an older version of the game that can no longer be read")]
    Older,
    /// A whole save that this version cannot read, and nothing says which version wrote it.
    #[error("this save cannot be read by this version of the game")]
    Unreadable,
}

impl SaveGameError {
    /// Whether the file itself is broken, so that the save before it is worth a try. A whole save of
    /// another build is not.
    fn is_damage(&self) -> bool {
        matches!(self, Self::NotASave | Self::Damaged)
    }
}

/// Where the save that was at `path` before the last one is kept.
pub fn backup_path(path: &Path) -> PathBuf {
    path.with_extension("bak")
}

/// Whether the file at `path` is a whole save by its checksum, of whatever build.
fn is_whole(path: &Path) -> bool {
    let whole = || -> std::io::Result<bool> {
        let mut file = File::open(path)?;
        let mut magic = [0u8; MAGIC.len()];
        file.read_exact(&mut magic)?;
        if &magic != MAGIC {
            return Ok(false);
        }
        std::io::copy(&mut GzDecoder::new(file), &mut std::io::sink())?;
        Ok(true)
    };
    whole().unwrap_or(false)
}

/// Keep the save at `path` as its backup. The file at `path` stays where it is throughout.
fn keep_backup(path: &Path) -> std::io::Result<()> {
    let next = path.with_extension("bak-new");
    let _ = std::fs::remove_file(&next);
    // A second name for the file takes no room on a full disk; not every file system has them.
    let kept = std::fs::hard_link(path, &next)
        .or_else(|_| std::fs::copy(path, &next).map(|_| ()))
        .and_then(|()| std::fs::rename(&next, backup_path(path)));
    // It is still there after a failure, or if the backup was this very file already.
    let _ = std::fs::remove_file(&next);
    kept
}

/// Give the save in `file`, which is to be `path`, a time after that of every save in its folder (T09-921). The lists and "Continue" go
/// by it, and the clock may have been ahead when one of those was made, or not be set yet.
fn make_newest(file: &File, path: &Path) {
    let time = |m: std::io::Result<std::fs::Metadata>| m.and_then(|m| m.modified()).ok();
    let newest = path
        .parent()
        .and_then(|folder| std::fs::read_dir(folder).ok())
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|e| e.path().extension() == path.extension())
        .filter_map(|e| time(e.metadata()))
        .max();
    if let (Some(newest), Some(now)) = (newest, time(file.metadata()))
        && now <= newest
        // Two seconds are the coarsest step of a file system (FAT).
        && let Some(after) = newest.checked_add(std::time::Duration::from_secs(2))
        && let Err(e) = file.set_modified(after)
    {
        tracing::warn!(path = %path.display(), "the save may be listed as an older one: {e}");
    }
}

/// Put what `write` writes at `path`: beside it first, and over it only when all of it is on the disk.
/// The save that was there becomes the backup, unless it is damaged: then the older backup is the
/// better one.
fn replace_save(
    path: &Path,
    write: impl FnOnce(&mut File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let new = path.with_extension("new");
    let written = File::create(&new).and_then(|mut file| {
        write(&mut file)?;
        make_newest(&file, path);
        file.sync_all()
    });
    let replaced = written.and_then(|()| {
        if is_whole(path)
            && let Err(e) = keep_backup(path)
        {
            // The new save is whole and on the disk: better than none.
            tracing::warn!(path = %path.display(), "the save before was not kept: {e}");
        }
        // A virus scanner may look at the save that is replaced just now (T10-208).
        ss2_core::replace::rename_patiently(&new, path)
    });
    if replaced.is_err() {
        // Half a file only takes room.
        let _ = std::fs::remove_file(&new);
    }
    replaced
}

/// A save whose state is not encoded yet (T08-022c): the frame takes a copy of the state
/// ([`PlaySession::freeze_state`], about a fifth of the time of encoding it on the levels measured) and the thread
/// that writes the file encodes it ([`Self::finish`]).
pub struct SaveDraft {
    /// What it is a save of.
    pub info: SaveInfo,
    /// The player's weapons and ammunition.
    pub weapons: Option<PlayerWeapons>,
    state: DraftState,
}

enum DraftState {
    Frozen(FrozenState),
    Encoded(Vec<u8>),
}

impl SaveDraft {
    /// The game being played by `session`, as it is now.
    #[must_use]
    pub fn of(info: SaveInfo, session: &PlaySession, weapons: Option<&PlayerWeapons>) -> Self {
        Self {
            info,
            weapons: weapons.cloned(),
            state: DraftState::Frozen(session.freeze_state()),
        }
    }

    /// Encode the state: the save as [`SaveGame::of`] would have made it.
    ///
    /// # Errors
    /// When the state cannot be encoded.
    pub fn finish(self) -> Result<SaveGame, SaveGameError> {
        let state = match self.state {
            DraftState::Frozen(frozen) => frozen.encode()?,
            DraftState::Encoded(bytes) => bytes,
        };
        Ok(SaveGame {
            info: self.info,
            weapons: self.weapons,
            state,
        })
    }
}

impl From<SaveGame> for SaveDraft {
    fn from(save: SaveGame) -> Self {
        Self {
            info: save.info,
            weapons: save.weapons,
            state: DraftState::Encoded(save.state),
        }
    }
}

/// A saved game in memory.
#[derive(Clone, Debug)]
pub struct SaveGame {
    /// What it is a save of.
    pub info: SaveInfo,
    /// The player's weapons and ammunition; `None` in a session without game data.
    pub weapons: Option<PlayerWeapons>,
    /// The session's state.
    pub state: Vec<u8>,
}

impl SaveGame {
    /// The game being played by `session`.
    ///
    /// # Errors
    /// When the state cannot be encoded.
    pub fn of(
        info: SaveInfo,
        session: &PlaySession,
        weapons: Option<&PlayerWeapons>,
    ) -> Result<Self, SaveGameError> {
        Ok(Self {
            info,
            weapons: weapons.cloned(),
            state: session.save_state()?,
        })
    }

    /// What to tell the player of a state that [`PlaySession::read_state`] or [`PlaySession::lay_state`] refused:
    /// a state that does not read, or has other entity classes, is of another version of the game, and the stamp says
    /// whether a newer or an older one.
    #[must_use]
    pub fn explain(&self, error: StateError) -> SaveGameError {
        match error {
            StateError::Decode(_) | StateError::Schema => {
                refusal(self.info.format, &self.info.build)
            }
            error => error.into(),
        }
    }

    /// Read the state of this save, before a level is given up for it.
    ///
    /// # Errors
    /// What [`Self::explain`] says.
    pub fn read_state(&self) -> Result<ReadState, SaveGameError> {
        PlaySession::read_state(&self.state).map_err(|e| self.explain(e))
    }

    /// The bytes of the file.
    ///
    /// # Errors
    /// When a value cannot be encoded.
    pub fn to_bytes(&self) -> Result<Vec<u8>, SaveGameError> {
        let mut packed = GzEncoder::new(MAGIC.to_vec(), Compression::fast());
        rmp_serde::encode::write_named(&mut packed, &self.info).map_err(StateError::Encode)?;
        rmp_serde::encode::write_named(&mut packed, &self.weapons).map_err(StateError::Encode)?;
        packed.write_all(&self.state)?;
        Ok(packed.finish()?)
    }

    /// Read the bytes of a file.
    ///
    /// # Errors
    /// When they are not a whole, undamaged save of this build.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, SaveGameError> {
        let packed = bytes.strip_prefix(MAGIC).ok_or(SaveGameError::NotASave)?;
        let mut unpacked = Vec::new();
        GzDecoder::new(packed)
            .take(MAX_UNPACKED)
            .read_to_end(&mut unpacked)
            .map_err(|_| SaveGameError::Damaged)?;
        let mut rest = unpacked.as_slice();
        let info: SaveInfo = match rmp_serde::decode::from_read(&mut rest) {
            Ok(info) => info,
            // A header this build cannot read: its stamp, if it has one, says why.
            Err(_) => {
                return Err(match rmp_serde::from_slice::<Stamp>(&unpacked) {
                    Ok(stamp) => refusal(stamp.format, &stamp.build),
                    Err(_) => SaveGameError::Unreadable,
                });
            }
        };
        info.check_format()?;
        let weapons = rmp_serde::decode::from_read(&mut rest)
            .map_err(|_| refusal(info.format, &info.build))?;
        Ok(Self {
            info,
            weapons,
            state: rest.to_vec(),
        })
    }

    /// Write the file at `path`. It is written beside it first and renamed over it, so that a
    /// failure leaves the save that was there; a success keeps that one as [`backup_path`].
    ///
    /// # Errors
    /// When it cannot be encoded or written.
    pub fn write(&self, path: &Path) -> Result<(), SaveGameError> {
        let bytes = self.to_bytes()?;
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        Ok(replace_save(path, |file| file.write_all(&bytes))?)
    }

    /// Read the file at `path`.
    ///
    /// # Errors
    /// When it cannot be read or is not a save of this build.
    pub fn read(path: &Path) -> Result<Self, SaveGameError> {
        Self::from_bytes(&std::fs::read(path)?)
    }

    /// Read the file at `path`, or its backup if the file is damaged; `true` when it is the backup.
    /// A file that is not there has no backup to speak of: it was removed on purpose.
    ///
    /// # Errors
    /// What is wrong with the file at `path`, when the backup does not help either.
    pub fn read_or_backup(path: &Path) -> Result<(Self, bool), SaveGameError> {
        match Self::read(path) {
            Ok(save) => Ok((save, false)),
            Err(e) if e.is_damage() => match Self::read(&backup_path(path)) {
                Ok(save) => Ok((save, true)),
                Err(_) => Err(e),
            },
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
#[path = "save_game_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "save_left_out_tests.rs"]
mod left_out;

#[cfg(test)]
#[path = "save_types_tests.rs"]
mod save_types_tests;
