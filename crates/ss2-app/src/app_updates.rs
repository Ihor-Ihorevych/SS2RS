//! The update from the player's side (T12-029): the quiet look at the start of the game, the two questions over the main menu, the line
//! that shows the download goes on, and the restart. What happens to the files is in [`crate::update`].
//!
//! A question only comes up while the player is at the main menu with nothing else open: never over a level, a film or a list.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use ss2_platform::link::open_link;
use ss2_ui::question::Question;
use ss2_ui::{CANVAS_W, Color, ScreenId, TextAlign, TextRun, Vec2};

use super::App;
use crate::state::Scene;
use crate::update::{self, Version};

/// How often the size of the download is looked at.
const LOOK_EVERY: Duration = Duration::from_millis(500);

/// How far the update is.
#[derive(Debug, Default)]
enum Stage {
    /// Nothing to do: switched off, nothing newer, answered with "no", or done.
    #[default]
    Idle,
    /// A thread asks GitHub.
    Looking(Receiver<Option<Version>>),
    /// There is a newer version; the player has not been asked yet.
    Found(Version),
    /// The question is open or was answered with "no", which holds until the next start.
    Asked(Version),
    /// A thread downloads it and puts it in place.
    Fetching(Version, Receiver<Result<(), String>>),
    /// It is in place; the player has not been told yet.
    InPlace,
    /// It could not be fetched or put in place.
    Failed(Version),
}

/// The update of this run of the game.
#[derive(Debug, Default)]
pub(super) struct Updates {
    stage: Stage,
    /// The file this program was started from; `None` where it cannot replace itself. Read at the start: once the file has been moved
    /// aside, some systems name the old one.
    program: Option<PathBuf>,
    /// The size of the download, and when it was looked at.
    fetched: Option<(Instant, u64)>,
}

impl Updates {
    /// Begin the look for a new version, on a thread of its own.
    fn look() -> Self {
        let program = (!cfg!(target_os = "android"))
            .then(|| std::env::current_exe().ok())
            .flatten();
        if program.as_deref().is_some_and(|p| !update::replaceable(p)) {
            tracing::debug!("a developer's own build: no look for a new version");
            return Self::default();
        }
        let (tell, told) = channel();
        let beside = program.clone();
        std::thread::spawn(move || {
            if let Some(program) = &beside {
                update::install::tidy(program);
            }
            // Nobody listens any more when the game was closed meanwhile.
            let _ = tell.send(update::newer());
        });
        Self {
            stage: Stage::Looking(told),
            program,
            fetched: None,
        }
    }

    /// Take what the threads have to say.
    fn hear(&mut self) {
        let next = match &self.stage {
            Stage::Looking(told) => match told.try_recv() {
                Ok(Some(version)) => Stage::Found(version),
                Err(TryRecvError::Empty) => return,
                Ok(None) | Err(TryRecvError::Disconnected) => Stage::Idle,
            },
            Stage::Fetching(version, told) => match told.try_recv() {
                Ok(Ok(())) => Stage::InPlace,
                Err(TryRecvError::Empty) => return,
                Ok(Err(why)) => {
                    tracing::warn!("no update to {version}: {why}");
                    Stage::Failed(*version)
                }
                Err(TryRecvError::Disconnected) => Stage::Failed(*version),
            },
            _ => return,
        };
        self.stage = next;
    }

    /// The question to ask now, at the main menu; it is asked once.
    fn question(&mut self) -> Option<Question> {
        match self.stage {
            Stage::Found(version) => {
                self.stage = Stage::Asked(version);
                // Without a program of its own to replace (a phone) the answer only opens the download: say what is left to do.
                Some(if self.program.is_none() {
                    Question::UpdateGameOnPhone
                } else {
                    Question::UpdateGame
                })
            }
            Stage::InPlace => {
                self.stage = Stage::Idle;
                Some(Question::RestartProgram)
            }
            _ => None,
        }
    }

    /// The line about the download, while there is one.
    fn line(&mut self) -> Option<String> {
        let Stage::Fetching(version, _) = &self.stage else {
            return None;
        };
        let now = Instant::now();
        let bytes = match self.fetched {
            Some((at, bytes)) if now.duration_since(at) < LOOK_EVERY => bytes,
            _ => {
                let bytes = self.program.as_deref().map_or(0, update::fetched_bytes);
                self.fetched = Some((now, bytes));
                bytes
            }
        };
        Some(format!(
            "Getting SS2RS {version}: {:.1} MB",
            bytes as f64 / 1e6
        ))
    }
}

impl App {
    /// At the start of an interactive run: look for a new version, unless the player switched that off.
    pub(super) fn look_for_updates(&mut self) {
        if self.coop_ux.prefs.looks_for_updates() {
            self.updates = Updates::look();
        }
    }

    /// Whether the player is at the main menu with nothing else open.
    fn rests_at_the_title(&self) -> bool {
        self.state.scene == Scene::Menu
            && self.menu.screen() == ScreenId::Title
            && self.menu.question().is_none()
            && self.phase.is_none()
            && self.movie.is_none()
            && self.demo.is_none()
            && self.wizard.is_none()
            && self.coop_screen.is_none()
            && self.profile_screen.is_none()
            && self.slots.is_none()
            && self.setup.is_none()
    }

    /// T10-199: a player without a graphics driver learns at the main menu, once, why the game is slow; it was in the log only.
    pub(super) fn tell_of_a_slow_picture(&mut self) {
        if self.slow_picture && self.notice.is_none() && self.rests_at_the_title() {
            self.slow_picture = false;
            self.tell(
                "The picture is drawn by the processor, so the game is very slow.\nInstall the newest driver of your graphics card (NVIDIA, AMD or Intel).",
            );
        }
    }

    /// Once a frame.
    pub(super) fn step_updates(&mut self) {
        if matches!(self.updates.stage, Stage::Idle | Stage::Asked(_)) {
            return;
        }
        self.updates.hear();
        if !self.rests_at_the_title() {
            return;
        }
        if let Some(question) = self.updates.question() {
            self.menu.ask(question);
        } else if let Stage::Failed(version) = self.updates.stage {
            self.updates.stage = Stage::Idle;
            self.tell(
                "The update did not work; the game is as it was.\nThe new version is at github.com/Ihor-Ihorevych/SS2RS/releases",
            );
            open_link(&version.page());
        }
    }

    /// The player said yes to the new version.
    pub(super) fn update_game(&mut self) {
        let Stage::Asked(version) = self.updates.stage else {
            return;
        };
        let Some(program) = self.updates.program.clone() else {
            // A phone's own installer asks the player and does the rest.
            self.updates.stage = Stage::Idle;
            if !open_link(&version.apk()) {
                self.tell("The new version is at\ngithub.com/Ihor-Ihorevych/SS2RS/releases");
            }
            return;
        };
        let (tell, told) = channel();
        std::thread::spawn(move || {
            // Nobody listens any more when the game was closed meanwhile.
            let _ = tell.send(update::fetch_and_install(version, &program));
        });
        self.updates.stage = Stage::Fetching(version, told);
    }

    /// The player said yes to the restart: this program ends as with "Quit", and the new one starts after it.
    pub(super) fn restart_program(&mut self) {
        if let Some(program) = self.updates.program.clone() {
            update::restart_with(program);
            self.exit = true;
        }
    }

    /// The line about the download, in the upper right corner of the menus.
    pub(super) fn draw_update_line(&mut self) {
        if self.state.scene != Scene::Menu {
            return;
        }
        if let Some(line) = self.updates.line() {
            let line = ss2_ui::own_text::say(self.hud.strings(), &line).into_owned();
            self.draw_list.texts.push(TextRun {
                pos: Vec2 {
                    x: CANVAS_W - 40.0,
                    y: 28.0,
                },
                text: line.into(),
                size: 30.0,
                color: Color([1.0, 0.9, 0.5, 1.0]),
                align: TextAlign::Right,
                wrap: None,
                spans: Vec::new(),
            });
        }
    }
}

#[cfg(test)]
#[path = "app_updates_tests.rs"]
mod tests;
