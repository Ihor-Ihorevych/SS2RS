//! The first-run wizard as a scene of the window (T10-019b, `docs/FIRST_RUN.md`).
//!
//! `main` shows it when [`crate::data_location::startup`] finds no usable install. The scene feeds input to the
//! [`DataWizard`], runs every command it gives on a worker thread (searching and checking read the disk for a
//! moment, and the window keeps drawing the "searching" or "checking" screen meanwhile), hands the answers back,
//! and once a folder is accepted (and remembered by the host) opens it for the level picker, again on a worker.
//!
//! The main menu's "Choose Game Folder..." shows it again ([`from_menu`], T10-035): there its quit rows read "Back to Menu", and
//! quitting only closes it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use ss2_ui::DrawList;
use ss2_ui::data_wizard::{DataWizard, WizardCommand, WizardInput, WizardView};

use crate::data_location::{Answer, Host, Step, unix_now};
use crate::import_flow::{FlowEvent, ImportFlow, system_validator};
use crate::level_session::GameData;
use crate::play::Levels;

/// Does the work of a command (normally [`Host::answer`]); runs on a worker thread.
pub(crate) type Answerer = Arc<dyn Fn(WizardCommand) -> Answer + Send + Sync>;
/// Opens the chosen folder for the level picker; runs on a worker thread.
pub(crate) type Opener = Arc<dyn Fn(&Path) -> Levels + Send + Sync>;
/// Makes the scene the main menu shows to choose another folder.
pub(crate) type SceneMaker = Box<dyn Fn() -> WizardScene>;

/// The wizard of the main menu's "Choose Game Folder...": it says why it shows, and its quit rows go back to the menu.
pub(crate) fn from_menu() -> DataWizard {
    let mut wizard = DataWizard::new(Some(
        "SS2RSWizard.ChooseAnother=Choose another Serious Sam 2 folder. The one in use stays until a new one is chosen."
            .into(),
    ));
    wizard.set_quit_label("Back to Menu");
    wizard
}

/// What a scene needs to offer the game-data import (T03-007) in front of the typed-path wizard.
#[derive(Clone)]
pub(crate) struct ImportOffer {
    /// The picker and the destination folder.
    pub setup: ss2_import::Setup,
    /// A sentence for the top of the welcome screen (why it shows).
    pub message: Option<String>,
    /// Whether the typed-path wizard is offered as a second way (a PC; a phone has no keyboard).
    pub can_type_path: bool,
    /// The label of the quit button.
    pub quit_label: &'static str,
}

impl ImportOffer {
    /// The offer for the real machine: `SS2_IMPORT_FROM` on a PC, the registered picker on Android; `None` when neither applies.
    /// `default_dest` is where a PC copy goes without `SS2_IMPORT_TO`.
    pub(crate) fn detect(
        message: Option<String>,
        default_dest: impl FnOnce() -> Option<PathBuf>,
    ) -> Option<Self> {
        let setup = ss2_import::backend::setup(|name| std::env::var(name).ok(), default_dest)?;
        Some(Self {
            setup,
            message,
            can_type_path: !cfg!(target_os = "android"),
            quit_label: "Quit",
        })
    }
}

/// What the app does after a frame of the wizard.
pub(crate) enum Outcome {
    /// Keep showing the wizard.
    Continue,
    /// The folder is chosen and opened: go to the menu with these levels.
    Ready(Box<Levels>),
    /// Leave the application.
    Quit,
}

/// The work the scene is waiting for.
enum Pending {
    None,
    Answer(Receiver<Answer>),
    Open(Receiver<Levels>),
}

/// The wizard scene.
pub(crate) struct WizardScene {
    wizard: DataWizard,
    answerer: Answerer,
    opener: Opener,
    pending: Pending,
    quit: bool,
    /// The game-data import, shown first while it is here and not set aside for the typed-path wizard.
    import: Option<ImportFlow>,
}

impl WizardScene {
    /// A scene that starts searching at once. `answerer` does the commands and `opener` opens the chosen folder.
    pub(crate) fn new(wizard: DataWizard, answerer: Answerer, opener: Opener) -> Self {
        let mut scene = Self {
            wizard,
            answerer,
            opener,
            pending: Pending::None,
            quit: false,
            import: None,
        };
        let first = scene.wizard.start();
        scene.command(first);
        scene
    }

    /// A scene that opens on the game-data import `flow`; the typed-path wizard starts searching only when the player asks for it.
    pub(crate) fn with_import(
        wizard: DataWizard,
        answerer: Answerer,
        opener: Opener,
        flow: ImportFlow,
    ) -> Self {
        Self {
            wizard,
            answerer,
            opener,
            pending: Pending::None,
            quit: false,
            import: Some(flow),
        }
    }

    /// The scene for the real machine: the host searches with `ss2_vfs::SystemEnvironment` and remembers the choice in `store`;
    /// the chosen folder is mounted with [`GameData::open`] (when that fails, which the check makes unlikely, only the test room is
    /// offered and the reason is logged).
    pub(crate) fn for_system(
        wizard: DataWizard,
        store: PathBuf,
        import: Option<ImportOffer>,
    ) -> Self {
        // Before there is game data only our own strings can be read, in the system's language.
        let mut wizard = wizard;
        let strings = crate::strings::load(None, &crate::strings::locale(None, ""));
        wizard.set_strings(strings.clone());
        let answerer: Answerer = Arc::new(move |command| {
            Host::new(&ss2_vfs::SystemEnvironment, store.clone(), unix_now()).answer(command)
        });
        let opener: Opener = Arc::new(|dir: &Path| {
            tracing::info!("game data folder {} (chosen in the wizard)", dir.display());
            Levels::new(
                GameData::open(dir)
                    .inspect_err(|e| tracing::warn!("cannot open the chosen folder: {e}"))
                    .ok(),
            )
        });
        match import {
            Some(offer) => {
                let mut flow = ImportFlow::new(
                    &offer.setup,
                    offer.message,
                    offer.can_type_path,
                    system_validator(),
                );
                flow.set_strings(strings);
                flow.set_quit_label(offer.quit_label);
                flow.set_finder(crate::import_flow::system_finder());
                flow.set_zip_finder(crate::import_flow::system_zip_finder());
                Self::with_import(wizard, answerer, opener, flow)
            }
            None => Self::new(wizard, answerer, opener),
        }
    }

    /// The translations of the wizard's screens (the menu's entry: those in force there).
    pub(crate) fn set_strings(&mut self, strings: ss2_ui::l10n::StringTable) {
        if let Some(flow) = &mut self.import {
            flow.set_strings(strings.clone());
        }
        self.wizard.set_strings(strings);
    }

    /// The wizard (for tests).
    #[cfg(test)]
    pub(crate) fn wizard(&self) -> &DataWizard {
        &self.wizard
    }

    /// Whether the import screens show (instead of the typed-path wizard).
    #[cfg(test)]
    pub(crate) fn importing(&self) -> bool {
        self.import.is_some()
    }

    /// Whether the player is typing a path (the keyboard then types instead of navigating).
    pub(crate) fn typing(&self) -> bool {
        self.import.is_none() && self.wizard.view() == WizardView::Manual
    }

    /// Whether a worker is busy.
    pub(crate) fn busy(&self) -> bool {
        !matches!(self.pending, Pending::None)
    }

    /// Whether the list of found folders is longer than the screen.
    pub(crate) fn scrollable(&self) -> bool {
        self.import.is_none() && self.wizard.scrollable()
    }

    /// The mouse wheel over the found folders.
    pub(crate) fn wheel(&mut self, lines: f32) {
        if self.import.is_none() {
            self.wizard.wheel(lines);
        }
    }

    /// A finger dragging the found folders.
    pub(crate) fn pan(&mut self, canvas_dy: f32) {
        if self.import.is_none() {
            self.wizard.pan(canvas_dy);
        }
    }

    /// Feed one input event.
    pub(crate) fn handle(&mut self, input: WizardInput) {
        if let Some(flow) = &mut self.import {
            // The import screens take navigation and the pointer; the keyboard has nothing to type there.
            if let WizardInput::Ui(ui) = input {
                let event = flow.handle(ui);
                self.flow_event(event);
            }
            return;
        }
        if self.busy() {
            return;
        }
        if let Some(command) = self.wizard.handle(input) {
            self.command(command);
        }
    }

    /// What the import flow asked for.
    fn flow_event(&mut self, event: FlowEvent) {
        match event {
            FlowEvent::None => {}
            // Remember the folder like the wizard does, then open it.
            FlowEvent::Accepted(dir) => self.command(WizardCommand::Accept(dir)),
            FlowEvent::Quit => self.quit = true,
            FlowEvent::TypePath => {
                self.import = None;
                let first = self.wizard.start();
                self.command(first);
            }
        }
    }

    fn command(&mut self, command: WizardCommand) {
        if command == WizardCommand::Quit {
            self.quit = true;
            return;
        }
        let (tx, rx) = channel();
        let answerer = self.answerer.clone();
        let spawned = std::thread::Builder::new()
            .name("ss2-data-wizard".into())
            .spawn(move || {
                let _ = tx.send(answerer(command));
            });
        match spawned {
            Ok(_) => self.pending = Pending::Answer(rx),
            Err(e) => {
                tracing::error!("cannot start the wizard's worker thread: {e}");
                self.quit = true;
            }
        }
    }

    fn open(&mut self, dir: PathBuf) {
        let (tx, rx) = channel();
        let opener = self.opener.clone();
        let spawned = std::thread::Builder::new()
            .name("ss2-data-open".into())
            .spawn(move || {
                let _ = tx.send(opener(&dir));
            });
        match spawned {
            Ok(_) => self.pending = Pending::Open(rx),
            Err(e) => {
                tracing::error!("cannot start the thread that opens the game data: {e}");
                self.quit = true;
            }
        }
    }

    /// Collect finished work; call once a frame.
    pub(crate) fn poll(&mut self) -> Outcome {
        if self.quit {
            return Outcome::Quit;
        }
        if let Some(flow) = &mut self.import {
            let event = flow.poll();
            self.flow_event(event);
        }
        match std::mem::replace(&mut self.pending, Pending::None) {
            Pending::None => {}
            Pending::Answer(rx) => match rx.try_recv() {
                Ok(answer) => match answer.apply(&mut self.wizard) {
                    Step::Continue => {}
                    Step::Chosen(dir) => self.open(dir),
                    Step::Quit => return Outcome::Quit,
                },
                Err(TryRecvError::Empty) => self.pending = Pending::Answer(rx),
                Err(TryRecvError::Disconnected) => {
                    tracing::error!("the wizard's worker thread stopped without an answer");
                    return Outcome::Quit;
                }
            },
            Pending::Open(rx) => match rx.try_recv() {
                Ok(levels) => return Outcome::Ready(Box::new(levels)),
                Err(TryRecvError::Empty) => self.pending = Pending::Open(rx),
                Err(TryRecvError::Disconnected) => {
                    tracing::error!("the thread that opens the game data stopped without a result");
                    return Outcome::Ready(Box::new(Levels::new(None)));
                }
            },
        }
        Outcome::Continue
    }

    /// Replace the contents of `list` with the wizard's screen.
    pub(crate) fn draw_into(&self, list: &mut DrawList) {
        match &self.import {
            Some(flow) => flow.draw_into(list),
            None => self.wizard.draw_into(list),
        }
    }
}

#[cfg(test)]
#[path = "wizard_scene_tests.rs"]
mod tests;
