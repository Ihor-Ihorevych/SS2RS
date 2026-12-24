//! What the player is told when a file of theirs cannot be written (T07-096): the settings, the key bindings, the best times, the
//! characters, the co-op address. Before this only the log said so, and the player found out at the next start, when the choices were gone.
//!
//! * **Once, in plain words.** The first failure of a kind puts one notice up (the app draws it for a few seconds, in the menu and in a level
//!   alike); the same failure again and again (every slider that is moved on a full disk) says nothing more, until a write of that kind has worked
//!   and the player has been told that it went wrong again. The log keeps every one, with the reason.
//! * **Nothing on disk is lost.** [`write_replacing`] writes a sibling file first and renames it over the old one only when all of it is
//!   written; a failure leaves the old file as it was and removes the half file.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// How long the app keeps a notice on the screen.
pub(crate) const NOTICE_SHOWN: Duration = Duration::from_secs(8);

/// The kinds of file that can fail, each told once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The options, the controls' bindings, the touch controls and the co-op address.
    Settings,
    /// The best time and score of each level.
    Records,
    /// The list of characters and which one is chosen.
    Profiles,
}

impl Kind {
    fn index(self) -> usize {
        self as usize
    }

    /// The notice: what was not kept, then what it means, in the smaller second line.
    fn text(self) -> &'static str {
        match self {
            Kind::Settings => {
                "Your settings could not be saved.\nThe disk may be full or the folder may be read-only. They hold until the game is closed."
            }
            Kind::Records => {
                "Your best times could not be saved.\nThe disk may be full or the folder may be read-only."
            }
            Kind::Profiles => {
                "Your choice of character could not be saved.\nThe disk may be full or the folder may be read-only."
            }
        }
    }
}

#[derive(Default)]
struct Told {
    /// A failure of this kind has been told and no write of it has worked since.
    told: [bool; 3],
    /// Notices not yet taken by the app.
    waiting: Vec<&'static str>,
}

static TOLD: Mutex<Told> = Mutex::new(Told {
    told: [false; 3],
    waiting: Vec::new(),
});

fn told() -> std::sync::MutexGuard<'static, Told> {
    TOLD.lock().unwrap_or_else(|e| e.into_inner())
}

/// A write of `kind` failed for `path` with `error`: the log gets the reason, the player a notice the first time.
pub(crate) fn failed(kind: Kind, path: &Path, error: &dyn std::fmt::Display) {
    tracing::warn!(path = %path.display(), "cannot write: {error}");
    let mut state = told();
    if !std::mem::replace(&mut state.told[kind.index()], true) {
        state.waiting.push(kind.text());
    }
}

/// A write of `kind` worked: the next failure is told again.
pub(crate) fn fine(kind: Kind) {
    told().told[kind.index()] = false;
}

/// Report the result of a write of `kind` to `path`, with `Ok` as the way it went.
pub(crate) fn report<E: std::fmt::Display>(kind: Kind, path: &Path, result: Result<(), E>) {
    match result {
        Ok(()) => fine(kind),
        Err(e) => failed(kind, path, &e),
    }
}

/// The notice to put up now, if one is waiting.
pub(crate) fn take_notice() -> Option<&'static str> {
    let mut state = told();
    (!state.waiting.is_empty()).then(|| state.waiting.remove(0))
}

/// Forget what was told (a test).
#[cfg(test)]
pub(crate) fn reset() {
    let mut state = told();
    state.told = [false; 3];
    state.waiting.clear();
}

/// The file `path` is written beside before it takes the place of the old one.
fn sibling(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    path.with_file_name(name)
}

/// Write `bytes` as the file `path`, whole or not at all: to a sibling first, then renamed over the old file. A failure (a full
/// disk, a read-only folder, a file another program holds) leaves what was at `path` untouched and no half file behind.
pub(crate) fn write_replacing(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = sibling(path);
    let done = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, path));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// Draw `text` (a first line, and a smaller second one after a `\n`) as a strip near the bottom of the screen.
pub(crate) fn draw_notice(list: &mut ss2_ui::DrawList, text: &str) {
    use ss2_ui::geometry::COVER;
    use ss2_ui::{CANVAS_H, CANVAS_W, Color, Quad, Rect, TextAlign, TextRun, Vec2};
    let top = CANVAS_H * 0.80;
    list.quads.push(Quad {
        rect: Rect {
            x: COVER.x,
            y: top,
            w: COVER.w,
            h: 120.0,
        },
        color: Color([0.0, 0.0, 0.0, 0.75]),
    });
    for (i, line) in text.lines().enumerate() {
        list.texts.push(TextRun {
            pos: Vec2 {
                x: CANVAS_W / 2.0,
                y: top + 16.0 + 46.0 * i as f32,
            },
            text: line.to_owned().into(),
            size: if i == 0 { 40.0 } else { 28.0 },
            color: Color([1.0, 0.9, 0.5, 1.0]),
            align: TextAlign::Center,
            wrap: None,
            spans: Vec::new(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The notices are process-wide: the tests that use them run one at a time.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    fn serial() -> std::sync::MutexGuard<'static, ()> {
        let guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        guard
    }

    #[test]
    fn a_failure_is_told_once_until_a_write_has_worked() {
        let _serial = serial();
        let path = Path::new("options.toml");
        failed(Kind::Settings, path, &"disk full");
        failed(Kind::Settings, path, &"disk full");
        let first = take_notice().expect("told");
        assert!(
            first.starts_with("Your settings could not be saved."),
            "{first}"
        );
        assert_eq!(take_notice(), None, "the second failure says nothing");
        // Another kind is told on its own.
        failed(Kind::Records, path, &"disk full");
        assert!(take_notice().unwrap().contains("best times"));
        // A write that worked, then a failure: told again.
        fine(Kind::Settings);
        failed(Kind::Settings, path, &"disk full");
        assert!(take_notice().is_some());
    }

    #[test]
    fn options_that_cannot_be_written_are_told_once_and_the_old_file_stays() {
        let _serial = serial();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("options.toml");
        let game = ss2_game::settings::GameSettings::default();
        crate::options::save_telling(&path, &game);
        assert_eq!(take_notice(), None, "a write that works says nothing");
        let before = std::fs::read(&path).unwrap();
        // Something else holds the place the half file would go: the write fails, as on a full disk.
        std::fs::create_dir(sibling(&path)).unwrap();
        let mut changed = game.clone();
        changed.gameplay.sprinting = !changed.gameplay.sprinting;
        crate::options::save_telling(&path, &changed);
        crate::options::save_telling(&path, &changed);
        let told = take_notice().expect("the player is told");
        assert!(
            told.starts_with("Your settings could not be saved."),
            "{told}"
        );
        assert_eq!(take_notice(), None, "once");
        assert_eq!(
            std::fs::read(&path).unwrap(),
            before,
            "the old file is as it was"
        );
    }

    #[test]
    fn a_write_that_fails_leaves_the_old_file_and_no_half_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("options.toml");
        write_replacing(&path, b"old").unwrap();
        // A folder where the sibling has to go: the write fails.
        std::fs::create_dir(sibling(&path)).unwrap();
        assert!(write_replacing(&path, b"new").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
        std::fs::remove_dir(sibling(&path)).unwrap();
        // A folder where the file itself stands: the rename fails, the sibling is removed.
        let blocked = dir.path().join("blocked.toml");
        std::fs::create_dir(&blocked).unwrap();
        assert!(write_replacing(&blocked, b"new").is_err());
        assert!(!sibling(&blocked).exists());
        write_replacing(&path, b"newer").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"newer");
    }
}
