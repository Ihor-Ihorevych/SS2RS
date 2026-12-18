//! Writing the automatic save off the frame: packing and writing a save of three megabytes held a frame for
//! tens of milliseconds at each chapter start (the player's log shows saves of 3.4 and 3.7 MB). The state is
//! encoded on the frame, as it stands then; the packing and the file are done by a thread. One writer runs at a
//! time and the next waits for it, so the saves land in the order they were asked. Whatever reads the save folder
//! calls [`flush`] first.

use std::path::PathBuf;
use std::sync::Mutex;
use std::thread::JoinHandle;

use ss2_game::save_game::SaveGame;

/// The writer that is running, if any.
static PENDING: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

/// Write `save` at `path` on a thread of its own, after the one before it.
pub(crate) fn write_later(save: SaveGame, path: PathBuf) {
    let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(before) = pending.take() {
        let _ = before.join();
    }
    let spawned = std::thread::Builder::new()
        .name("save-writer".into())
        .spawn(move || {
            if let Err(e) = save.write(&path) {
                tracing::warn!(path = %path.display(), "the save was not written: {e}");
            }
        });
    match spawned {
        Ok(handle) => *pending = Some(handle),
        Err(e) => tracing::warn!("no thread to write the save: {e}"),
    }
}

/// Wait until every save asked for is on disk.
pub(crate) fn flush() {
    let handle = PENDING.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(handle) = handle {
        let _ = handle.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_game::save_game::SaveInfo;

    fn save(name: &str, state: u8) -> SaveGame {
        SaveGame {
            info: SaveInfo {
                level_id: "1_1_jungle".into(),
                level_name: "Jungle".into(),
                name: name.into(),
                carry: None,
                difficulty: None,
            },
            weapons: None,
            state: vec![state; 1000],
        }
    }

    #[test]
    fn a_save_written_later_is_there_after_the_flush_and_the_last_one_asked_wins() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("autosave.ss2save");
        write_later(save("first", 1), path.clone());
        write_later(save("second", 2), path.clone());
        flush();
        let read = SaveGame::read(&path).unwrap();
        assert_eq!(read.info.name, "second");
        assert_eq!(read.state, vec![2; 1000]);
        flush();
    }
}
