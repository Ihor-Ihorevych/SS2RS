//! Putting a new version in the place of the one that runs. A running program can be renamed on every system but not overwritten, so each
//! file is moved aside and the new one takes its name; what was moved aside is removed at the next start ([`tidy`]).

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{Version, fetch};

/// The folder beside the program in which an update is made ready.
const WORK: &str = "ss2rs-update";
/// The ending of a file that was moved aside.
const ASIDE: &str = "old-update";
/// The files of a release beside the program itself; each is replaced only where the player still has it.
const OTHERS: [&str; 4] = [
    if cfg!(windows) {
        "ss2-server.exe"
    } else {
        "ss2-server"
    },
    "LICENSE",
    "NOTICE",
    "README.md",
];

/// The program's name in a release.
pub(super) fn app_name() -> &'static str {
    if cfg!(windows) {
        "ss2-app.exe"
    } else {
        "ss2-app"
    }
}

fn folder_of(program: &Path) -> &Path {
    program.parent().unwrap_or(Path::new("."))
}

/// `<path>.old-update`.
fn aside(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".");
    name.push(ASIDE);
    name.into()
}

/// The folder in which an update of `program` is made ready.
pub(super) fn work_path(program: &Path) -> PathBuf {
    folder_of(program).join(WORK)
}

/// That folder, new and empty; gone again when this is dropped.
pub(super) struct WorkFolder(PathBuf);

impl WorkFolder {
    /// `Err` when the game's folder cannot be written to, before anything was downloaded.
    pub(super) fn new(program: &Path) -> Result<Self, String> {
        let path = work_path(program);
        let made = remove(&path).and_then(|()| std::fs::create_dir(&path));
        made.map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Self(path))
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for WorkFolder {
    fn drop(&mut self) {
        if let Err(e) = remove(&self.0) {
            tracing::warn!("{} stays: {e}", self.0.display());
        }
    }
}

/// Remove a file or a folder; one that is not there is fine.
fn remove(path: &Path) -> io::Result<()> {
    let removed = match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(e) => Err(e),
    };
    match removed {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Whether the new program starts on this machine and is the version it should be: a Linux it was not built for, or a guard that keeps it from
/// starting, shows here and not after the old one is gone.
pub(super) fn starts_as(program: &Path, version: Version) -> Result<(), String> {
    let said = |e: io::Error| format!("the new version does not start here: {e}");
    let mut child = fetch::quiet(program)
        .arg("--version")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(said)?;
    let until = Instant::now() + Duration::from_secs(60);
    while child.try_wait().map_err(said)?.is_none() {
        if Instant::now() > until {
            // It may have ended by itself by now.
            let _ = child.kill();
            let _ = child.wait();
            return Err("the new version does not answer".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let out = child.wait_with_output().map_err(said)?;
    let text = String::from_utf8_lossy(&out.stdout);
    if out.status.success() && text.split_whitespace().last() == Some(&version.to_string()) {
        return Ok(());
    }
    Err(format!(
        "the new version says {:?} ({})",
        text.trim(),
        out.status
    ))
}

/// Put the files of the folder `new` in the place of `program` and those beside it. When one cannot be replaced, all are put back.
pub(super) fn swap(new: &Path, program: &Path) -> Result<(), String> {
    let folder = folder_of(program);
    // The program is the last one: until then nothing that matters has changed.
    let files = OTHERS
        .iter()
        .map(|name| (new.join(name), folder.join(name)))
        .filter(|(from, to)| from.is_file() && to.is_file())
        .chain([(new.join(app_name()), program.to_owned())]);
    let mut done: Vec<PathBuf> = Vec::new();
    for (from, to) in files {
        if let Err(e) = replace(&from, &to) {
            for to in done.iter().rev() {
                if let Err(e) = put_back(to) {
                    tracing::error!("{} could not be put back: {e}", to.display());
                }
            }
            return Err(format!("{}: {e}", to.display()));
        }
        done.push(to);
    }
    Ok(())
}

/// Move `to` aside and `from` in its place, or leave `to` as it was.
fn replace(from: &Path, to: &Path) -> io::Result<()> {
    let old = aside(to);
    remove(&old)?;
    std::fs::rename(to, &old)?;
    std::fs::rename(from, to).inspect_err(|_| {
        if let Err(e) = std::fs::rename(&old, to) {
            tracing::error!("{} could not be put back: {e}", to.display());
        }
    })
}

fn put_back(to: &Path) -> io::Result<()> {
    remove(to)?;
    std::fs::rename(aside(to), to)
}

/// Remove what an update left beside `program`: the files moved aside and a folder of a download that was cut off. Only names an update
/// gives. Waits a little for the old program to end.
pub(crate) fn tidy(program: &Path) {
    let folder = folder_of(program);
    let left = OTHERS
        .iter()
        .map(|name| aside(&folder.join(name)))
        .chain([aside(program), work_path(program)]);
    for path in left {
        for attempt in 0..10 {
            match remove(&path) {
                Ok(()) => break,
                Err(e) if attempt == 9 => tracing::info!("{} stays: {e}", path.display()),
                Err(_) => std::thread::sleep(Duration::from_millis(500)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A game folder with a program of another name, and a new version beside it.
    fn folders() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().expect("a folder");
        let game = tmp.path().join("game");
        let new = tmp.path().join("new");
        for dir in [&game, &new] {
            std::fs::create_dir(dir).expect("a folder");
        }
        let program = game.join("my game.exe");
        write(&program, "old program");
        write(&game.join("README.md"), "old readme");
        write(&game.join("notes.txt"), "the player's");
        write(&new.join(app_name()), "new program");
        write(&new.join("README.md"), "new readme");
        write(&new.join("LICENSE"), "licence");
        (tmp, program, new)
    }

    fn write(path: &Path, text: &str) {
        std::fs::write(path, text).expect("written");
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap_or_else(|e| format!("{e:?}"))
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(folder)
            .expect("a folder")
            .flatten()
            .map(|f| f.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn the_new_files_take_the_names_of_the_old_ones() {
        let (_tmp, program, new) = folders();
        let game = folder_of(&program);
        swap(&new, &program).expect("replaced");
        assert_eq!(read(&program), "new program");
        assert_eq!(read(&game.join("README.md")), "new readme");
        assert_eq!(read(&aside(&program)), "old program", "it still runs");
        tidy(&program);
        // The player's own file stays; a file the player had thrown away does not come back.
        assert_eq!(names(game), ["README.md", "my game.exe", "notes.txt"]);
        assert_eq!(read(&game.join("notes.txt")), "the player's");
    }

    #[test]
    fn when_one_file_cannot_be_replaced_all_stay_as_they_were() {
        let (_tmp, program, new) = folders();
        let game = folder_of(&program);
        // The new program is missing: the readme was replaced before that shows.
        std::fs::remove_file(new.join(app_name())).expect("removed");
        let why = swap(&new, &program).expect_err("refused");
        assert!(why.contains("my game.exe"), "{why}");
        assert_eq!(read(&program), "old program");
        assert_eq!(read(&game.join("README.md")), "old readme");
        assert_eq!(names(game), ["README.md", "my game.exe", "notes.txt"]);
    }

    #[test]
    fn the_work_folder_starts_empty_and_goes_away() {
        let (_tmp, program, _new) = folders();
        let left = work_path(&program);
        std::fs::create_dir(&left).expect("a folder");
        write(&left.join("ss2rs-0.0.9.zip"), "half a download");
        assert_eq!(super::super::fetched_bytes(&program), 15);
        {
            let work = WorkFolder::new(&program).expect("writable");
            assert_eq!(work.path(), left);
            assert!(names(&left).is_empty());
        }
        assert!(!left.exists());
    }

    #[test]
    fn a_folder_that_cannot_be_written_to_is_told_at_once() {
        let (_tmp, program, _new) = folders();
        // No folder can be made where a file is the parent.
        assert!(WorkFolder::new(&program.join("ss2-app")).is_err());
    }
}
