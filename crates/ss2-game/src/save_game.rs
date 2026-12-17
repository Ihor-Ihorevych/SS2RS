//! A saved game: what a file holds and how it is written (T10-045).
//!
//! The format is our own; saves of the original are not read. A file is the magic `SS2RSAVE`,
//! then a gzip stream (its checksum catches damage) of the [`SaveInfo`], the player's weapons and
//! the session's state ([`PlaySession::save_state`]).

use std::io::{Read, Write};
use std::path::Path;

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};

use crate::campaign::PlayerCarry;
use crate::difficulty::Difficulty;
use crate::play::{PlaySession, StateError};
use crate::weapon_switch::PlayerWeapons;

const MAGIC: &[u8; 8] = b"SS2RSAVE";
/// The largest state a save may unpack to: far above a level's, so that a damaged file cannot
/// make the reader allocate without bound.
const MAX_UNPACKED: u64 = 256 * 1024 * 1024;

/// What a save says about itself.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SaveInfo {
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
}

impl SaveInfo {
    /// What the file at `path` says of itself, without reading the state after it (for a list of saves).
    ///
    /// # Errors
    /// When the file cannot be read or is not a save.
    pub fn read(path: &Path) -> Result<Self, SaveGameError> {
        let mut file = std::fs::File::open(path)?;
        let mut magic = [0u8; MAGIC.len()];
        file.read_exact(&mut magic)?;
        if &magic != MAGIC {
            return Err(SaveGameError::NotASave);
        }
        let info =
            rmp_serde::decode::from_read(GzDecoder::new(file)).map_err(StateError::Decode)?;
        Ok(info)
    }
}

/// Why a save could not be written or read.
#[derive(Debug, thiserror::Error)]
pub enum SaveGameError {
    /// The file could not be read or written.
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// The file is not a saved game.
    #[error("not a saved game")]
    NotASave,
    /// The state in it cannot be written or read back.
    #[error(transparent)]
    State(#[from] StateError),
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
            .read_to_end(&mut unpacked)?;
        let mut rest = unpacked.as_slice();
        let info = rmp_serde::decode::from_read(&mut rest).map_err(StateError::Decode)?;
        let weapons = rmp_serde::decode::from_read(&mut rest).map_err(StateError::Decode)?;
        Ok(Self {
            info,
            weapons,
            state: rest.to_vec(),
        })
    }

    /// Write the file at `path`. It is written beside it first and renamed over it, so that a
    /// failure leaves the save that was there.
    ///
    /// # Errors
    /// When it cannot be encoded or written.
    pub fn write(&self, path: &Path) -> Result<(), SaveGameError> {
        let bytes = self.to_bytes()?;
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let new = path.with_extension("new");
        std::fs::write(&new, bytes)?;
        std::fs::rename(&new, path)?;
        Ok(())
    }

    /// Read the file at `path`.
    ///
    /// # Errors
    /// When it cannot be read or is not a save of this build.
    pub fn read(path: &Path) -> Result<Self, SaveGameError> {
        Self::from_bytes(&std::fs::read(path)?)
    }
}

#[cfg(test)]
#[path = "save_game_tests.rs"]
mod tests;
