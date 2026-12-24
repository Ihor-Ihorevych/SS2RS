//! Writing the automatic save off the frame: packing and writing a save of three megabytes held a frame for
//! tens of milliseconds at each chapter start (the player's log shows saves of 3.4 and 3.7 MB). The frame takes a
//! copy of the state as it stands then (`SaveDraft`: a fifth of the time of encoding it, measured on three levels,
//! T08-022c); the encoding, the packing and the file are done by a thread. One writer runs at a time and the next
//! waits for it, so the saves land in the order they were asked. Whatever reads the save folder, a load, leaving the
//! level and the end of the app call [`flush`] first.
//!
//! What goes wrong on the thread is kept until the app that saves into that folder asks for it
//! ([`take_problems`]) and tells the player.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::thread::JoinHandle;

use ss2_game::save_game::SaveDraft;

/// The writer that is running, if any, and the file it writes.
static PENDING: Mutex<Option<(PathBuf, JoinHandle<()>)>> = Mutex::new(None);

/// What the player has to be told about the saves, with the folder it is about.
static PROBLEMS: Mutex<Vec<(PathBuf, String)>> = Mutex::new(Vec::new());

/// Keep `text`, about the save at `path`, for the player.
pub(crate) fn report(path: &Path, text: String) {
    tracing::warn!(path = %path.display(), "{text}");
    let folder = path.parent().unwrap_or(path).to_path_buf();
    PROBLEMS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push((folder, text));
}

/// What was reported about the saves in `folder` since the last call.
pub(crate) fn take_problems(folder: &Path) -> Vec<String> {
    PROBLEMS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .extract_if(.., |(of, _)| of == folder)
        .map(|(_, text)| text)
        .collect()
}

/// Wait for a writer; one that panicked has not written its save.
fn wait((path, handle): (PathBuf, JoinHandle<()>)) {
    if handle.join().is_err() {
        report(&path, "The game was not saved: internal error".to_string());
    }
}

/// Write `save` at `path` on a thread of its own, after the one before it.
pub(crate) fn write_later(save: impl Into<SaveDraft>, path: PathBuf) {
    let draft = save.into();
    let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(before) = pending.take() {
        wait(before);
    }
    let file = path.clone();
    let spawned = std::thread::Builder::new()
        .name("save-writer".into())
        .spawn(move || {
            let written = draft.finish().and_then(|save| {
                let bytes = save.state.len();
                save.write(&path)?;
                tracing::debug!(path = %path.display(), bytes, "game saved");
                Ok(())
            });
            if let Err(e) = written {
                report(&path, format!("The game was not saved: {e}"));
            }
        });
    match spawned {
        Ok(handle) => *pending = Some((file, handle)),
        Err(e) => report(&file, format!("The game was not saved: {e}")),
    }
}

/// Wait until every save asked for is on disk.
pub(crate) fn flush() {
    // The lock is held while waiting: a second caller must not find the queue empty while the save is still written.
    let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(running) = pending.take() {
        wait(running);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_game::save_game::{SaveGame, SaveInfo};

    fn save(name: &str, state: u8) -> SaveGame {
        SaveGame {
            info: SaveInfo {
                level_id: "1_1_jungle".into(),
                level_name: "Jungle".into(),
                name: name.into(),
                carry: None,
                team: Vec::new(),
                difficulty: None,
                progress: None,
                mods: Vec::new(),
                totals: None,
                debris: Vec::new(),
                ..SaveInfo::default()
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
        assert!(take_problems(folder.path()).is_empty());
    }

    #[test]
    fn a_save_that_could_not_be_written_later_is_reported_once_to_its_own_folder() {
        let folder = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        // A folder stands where the save has to go.
        let path = folder.path().join("autosave.ss2save");
        std::fs::create_dir(&path).unwrap();
        write_later(save("first", 1), path);
        flush();
        assert!(take_problems(other.path()).is_empty());
        let told = take_problems(folder.path());
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(told[0].starts_with("The game was not saved: "), "{told:?}");
        assert!(take_problems(folder.path()).is_empty());
    }
}
