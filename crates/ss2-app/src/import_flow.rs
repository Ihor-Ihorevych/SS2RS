//! The game-data import as a flow of screens (T03-007, `docs/ANDROID.md`): the welcome screen, the system's folder picker,
//! the copy with its progress, and the check of the copy as an install of the game.
//!
//! The parts that do the work are in `ss2-import` (the copy, the picker trait); the screens are `ss2_ui::import_screen`. This
//! file joins them: it answers the screen's commands, polls the picker and the copy once a frame, and when the copy is
//! complete runs the PC's own install check on it (`ss2_vfs::check_install`, on a worker thread) before the app accepts it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use ss2_import::fs::FsDest;
use ss2_import::job::{ImportJob, JobState};
use ss2_import::plan::Plan;
use ss2_import::{Backend, ImportError, PickState, Setup, SourceTree, format_bytes};
use ss2_ui::DrawList;
use ss2_ui::UiInput;
use ss2_ui::import_screen::{CopyView, ImportCommand, ImportScreen, ImportView};

/// Where a PC import copies to when `SS2_IMPORT_TO` is not set: `game-data` beside the configuration folder.
pub(crate) fn default_destination(paths: &ss2_platform_api::PlatformPaths) -> PathBuf {
    paths.config_dir.with_file_name("game-data")
}

/// What the check of a finished copy says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Verdict {
    /// Whether the copy can be played from.
    pub usable: bool,
    /// One line.
    pub headline: String,
    /// The details, one per line.
    pub lines: Vec<String>,
}

/// Checks the folder the copy went into (runs on a worker thread).
pub(crate) type Validator = Arc<dyn Fn(&Path) -> Verdict + Send + Sync>;

/// The PC's install check on a folder: the one the wizard and `ss2-doctor` use.
pub(crate) fn system_validator() -> Validator {
    Arc::new(|dir: &Path| {
        let summary = ss2_vfs::summarize(&ss2_vfs::check_install(dir));
        Verdict {
            usable: summary.usable,
            headline: summary.headline,
            lines: summary.lines,
        }
    })
}

/// What the scene must do after the flow moved.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FlowEvent {
    /// Nothing.
    None,
    /// The copy is complete and passed the check: remember this folder and open it.
    Accepted(PathBuf),
    /// Leave the application (or close the screen).
    Quit,
    /// The player wants the typed-path wizard.
    TypePath,
}

enum Stage {
    Welcome,
    Picking,
    Copying {
        job: ImportJob,
        note: Option<String>,
    },
    Verifying(Receiver<Verdict>),
    Accepted,
}

/// The import flow. See the module documentation.
pub(crate) struct ImportFlow {
    screen: ImportScreen,
    backend: Arc<dyn Backend>,
    dest_dir: PathBuf,
    validator: Validator,
    stage: Stage,
    source: Option<Arc<dyn SourceTree>>,
}

/// The sentence that says what a plan leaves behind: `Not copied, the engine does not read them: Bin (...), ...`.
fn left_behind(plan: &Plan) -> Option<String> {
    if plan.skipped.is_empty() {
        return None;
    }
    let mut parts: Vec<String> = plan
        .skipped
        .iter()
        .take(6)
        .map(|s| format!("{} ({})", s.name, s.reason))
        .collect();
    if plan.skipped.len() > 6 {
        parts.push(format!("{} more", plan.skipped.len() - 6));
    }
    Some(format!(
        "Not copied, because the engine does not read them: {}.",
        parts.join(", ")
    ))
}

fn copy_view(folder: &str, snap: &ss2_import::Snapshot, note: Option<&String>) -> CopyView {
    let shown = (snap.files_done + 1).min(snap.files_total);
    let mut detail = if snap.bytes_total > 0 {
        format!(
            "{} of {}",
            format_bytes(snap.bytes_done),
            format_bytes(snap.bytes_total)
        )
    } else {
        format!("{} copied", format_bytes(snap.bytes_done))
    };
    if snap.files_resumed > 0 {
        detail.push_str(&format!(
            " ({} already there from before)",
            snap.files_resumed
        ));
    }
    CopyView {
        folder: folder.into(),
        fraction: snap.fraction(),
        headline: if snap.files_total == 0 {
            "Getting ready...".into()
        } else {
            format!("Copying file {shown} of {}", snap.files_total)
        },
        detail,
        current: snap.current.clone(),
        note: note.cloned(),
    }
}

impl ImportFlow {
    /// A flow that starts at the welcome screen. `message` says why it shows, `can_type_path` offers the PC wizard.
    pub(crate) fn new(
        setup: &Setup,
        message: Option<String>,
        can_type_path: bool,
        validator: Validator,
    ) -> Self {
        let mut flow = Self {
            screen: ImportScreen::new(message, can_type_path),
            backend: setup.backend.clone(),
            dest_dir: setup.dest.clone(),
            validator,
            stage: Stage::Welcome,
            source: None,
        };
        flow.show_welcome();
        flow
    }

    /// Name the quit button.
    pub(crate) fn set_quit_label(&mut self, label: &'static str) {
        self.screen.set_quit_label(label);
    }

    /// The screen (for tests).
    #[cfg(test)]
    pub(crate) fn screen(&self) -> &ImportScreen {
        &self.screen
    }

    fn show_welcome(&mut self) {
        let remembered = self.backend.remembered().map(|tree| tree.label());
        self.stage = Stage::Welcome;
        self.screen.show(ImportView::Welcome { remembered });
    }

    fn fail(&mut self, message: String, hint: String, can_retry: bool) {
        tracing::warn!("game-data import: {message}");
        self.stage = Stage::Welcome;
        self.screen.show(ImportView::Failed {
            message,
            hint,
            can_retry: can_retry && self.source.is_some(),
        });
    }

    fn fail_with(&mut self, error: &ImportError) {
        // A wrong folder is not helped by trying it again.
        let retry = !matches!(
            error,
            ImportError::NoArchives | ImportError::NotThisGame { .. }
        );
        self.fail(error.message(), error.hint().into(), retry);
    }

    fn start_job(&mut self, source: Arc<dyn SourceTree>) {
        let backend = self.backend.clone();
        let dir = self.dest_dir.clone();
        let free_dir = dir.clone();
        let dest = Arc::new(
            FsDest::new(dir).with_free_space(Box::new(move || backend.free_space(&free_dir))),
        );
        self.source = Some(source.clone());
        match ImportJob::start(source.clone(), dest) {
            Ok(job) => {
                self.screen.show(ImportView::Reading {
                    folder: source.label(),
                });
                self.stage = Stage::Copying { job, note: None };
            }
            Err(e) => self.fail_with(&e),
        }
    }

    /// Feed one input.
    pub(crate) fn handle(&mut self, input: UiInput) -> FlowEvent {
        let Some(command) = self.screen.handle(input) else {
            return FlowEvent::None;
        };
        match command {
            ImportCommand::Pick => match self.backend.start_pick() {
                Ok(()) => {
                    self.stage = Stage::Picking;
                    self.screen.show(ImportView::Picking);
                }
                Err(reason) => self.fail(
                    format!("The folder picker could not be opened ({reason})."),
                    "Try again. If it keeps failing, put the install in the app's game-data folder with a file manager or adb.".into(),
                    false,
                ),
            },
            ImportCommand::UseRemembered => match self.backend.remembered() {
                Some(source) => self.start_job(source),
                None => self.fail(
                    "The folder you picked before can no longer be read.".into(),
                    "Choose the folder again.".into(),
                    false,
                ),
            },
            ImportCommand::Retry => match self.source.clone() {
                Some(source) => self.start_job(source),
                None => self.show_welcome(),
            },
            ImportCommand::Cancel => match &self.stage {
                Stage::Copying { job, .. } => job.cancel(),
                _ => self.show_welcome(),
            },
            ImportCommand::Back => self.show_welcome(),
            ImportCommand::TypePath => return FlowEvent::TypePath,
            ImportCommand::Quit => return FlowEvent::Quit,
        }
        FlowEvent::None
    }

    /// Move the flow on; call once a frame.
    pub(crate) fn poll(&mut self) -> FlowEvent {
        enum Next {
            Nothing,
            Welcome,
            Cancelled,
            Start(Arc<dyn SourceTree>),
            Fail(String, String, bool),
            FailWith(ImportError),
            Show(CopyView),
            Verify,
            Accept,
        }
        let next = match &mut self.stage {
            Stage::Welcome | Stage::Accepted => Next::Nothing,
            Stage::Picking => match self.backend.poll_pick() {
                PickState::Picked(source) => Next::Start(source),
                PickState::Cancelled => Next::Welcome,
                PickState::Failed(reason) => Next::Fail(
                    format!("The folder picker did not give a folder ({reason})."),
                    "Try again and pick the folder that holds All_PC_01.gro.".into(),
                    false,
                ),
                PickState::Idle | PickState::Waiting => Next::Nothing,
            },
            Stage::Copying { job, note } => match job.state() {
                JobState::Reading => Next::Nothing,
                JobState::Copying { plan } => {
                    if note.is_none() {
                        *note = left_behind(&plan);
                    }
                    let folder = self.source.as_ref().map_or_else(String::new, |s| s.label());
                    Next::Show(copy_view(&folder, &job.progress(), note.as_ref()))
                }
                JobState::Finished { .. } => Next::Verify,
                JobState::Failed(error) => Next::FailWith(error),
                JobState::Cancelled => Next::Cancelled,
            },
            Stage::Verifying(rx) => match rx.try_recv() {
                Ok(verdict) if verdict.usable => Next::Accept,
                Ok(verdict) => {
                    let mut message = verdict.headline;
                    for line in verdict.lines.iter().take(3) {
                        message.push(' ');
                        message.push_str(line.trim());
                    }
                    Next::Fail(
                        message,
                        "The copy is not a complete install of the game. Choose the folder of your own Serious Sam 2 install again.".into(),
                        false,
                    )
                }
                Err(TryRecvError::Empty) => Next::Nothing,
                Err(TryRecvError::Disconnected) => Next::Fail(
                    "The check of the copy stopped without an answer.".into(),
                    "Try again.".into(),
                    true,
                ),
            },
        };
        match next {
            Next::Nothing => {}
            Next::Welcome => self.show_welcome(),
            Next::Cancelled => {
                self.show_welcome();
                self.screen.set_message(Some(
                    "Cancelled. The files already copied are kept; choosing the folder again continues."
                        .into(),
                ));
            }
            Next::Start(source) => self.start_job(source),
            Next::Fail(message, hint, retry) => self.fail(message, hint, retry),
            Next::FailWith(error) => self.fail_with(&error),
            Next::Show(view) => self.screen.show(ImportView::Copying(view)),
            Next::Verify => self.verify(),
            Next::Accept => {
                self.stage = Stage::Accepted;
                self.screen.show(ImportView::Done);
                return FlowEvent::Accepted(self.dest_dir.clone());
            }
        }
        FlowEvent::None
    }

    /// The copy is whole: check it on a worker thread.
    fn verify(&mut self) {
        let (tx, rx) = channel();
        let validator = self.validator.clone();
        let dir = self.dest_dir.clone();
        let spawned = std::thread::Builder::new()
            .name("ss2-import-check".into())
            .spawn(move || {
                let _ = tx.send(validator(&dir));
            });
        match spawned {
            Ok(_) => {
                self.screen.show(ImportView::Verifying);
                self.stage = Stage::Verifying(rx);
            }
            Err(e) => self.fail(
                format!("The check of the copy could not start ({e})."),
                "Restart the app.".into(),
                false,
            ),
        }
    }

    /// Replace the contents of `list` with the screen.
    pub(crate) fn draw_into(&self, list: &mut DrawList) {
        self.screen.draw_into(list);
    }
}

#[cfg(test)]
#[path = "import_flow_tests.rs"]
mod tests;
