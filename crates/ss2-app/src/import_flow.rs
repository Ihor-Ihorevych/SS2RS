//! The game-data import as a flow of screens (T03-007, `docs/ANDROID.md`): the welcome screen, the system's folder picker,
//! the copy with its progress, and the check of the copy as an install of the game.
//!
//! The parts that do the work are in `ss2-import` (the copy, the picker trait); the screens are `ss2_ui::import_screen`. This
//! file joins them: it answers the screen's commands, polls the picker and the copy once a frame, and when the copy is
//! complete runs the PC's own install check on it (`ss2_vfs::check_install`, on a worker thread) before the app accepts it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use ss2_import::copy::CopyReport;
use ss2_import::fs::{FsDest, FsSource};
use ss2_import::job::{ImportJob, JobState};
use ss2_import::leftovers::{self, Cleanup};
use ss2_import::patch::{self, PresentCopy};
use ss2_import::plan::{LeftMod, Plan};
use ss2_import::progress::{Pace, Snapshot};
use ss2_import::{Backend, ImportError, PickState, Setup, SourceTree, format_bytes};
use ss2_ui::DrawList;
use ss2_ui::UiInput;
use ss2_ui::import_screen::{AccessState, CopyView, ImportCommand, ImportScreen, ImportView};
use ss2_ui::import_texts as words;

/// Where a PC import copies to when `SS2_IMPORT_TO` is not set: `game-data` beside the configuration folder.
pub(crate) fn default_destination(paths: &ss2_platform_api::PlatformPaths) -> PathBuf {
    paths.config_dir.with_file_name("game-data")
}

/// Looks in the usual folders of a phone's main storage for an install (a worker-free, quick look; see
/// [`crate::data_location::phone_candidate`]).
pub(crate) type Finder = Arc<dyn Fn() -> Option<PathBuf> + Send + Sync>;

/// The finder of the real machine: discovery's phone folders.
pub(crate) fn system_finder() -> Finder {
    Arc::new(|| {
        crate::data_location::phone_candidate(&ss2_vfs::discover(&ss2_vfs::SystemEnvironment, None))
    })
}

/// Looks through a phone's storages for a ZIP file with the game in it (T03-157); slow, so it runs on a worker thread.
pub(crate) type ZipFinder = Arc<dyn Fn() -> Option<Arc<dyn SourceTree>> + Send + Sync>;

/// The ZIP finder of the real machine.
pub(crate) fn system_zip_finder() -> ZipFinder {
    Arc::new(|| {
        ss2_vfs::phone_storages(&ss2_vfs::SystemEnvironment)
            .into_iter()
            .find_map(|root| {
                let storage: Arc<dyn SourceTree> = Arc::new(FsSource::new(root));
                ss2_import::zip_source::find_game_zip(&storage)
            })
            .map(|zip| Arc::new(zip) as Arc<dyn SourceTree>)
    })
}

const NOT_FOUND_MESSAGE: &str = "The game was not found on this phone. Copy your Serious Sam 2 folder, the one that holds All_PC_01.gro, or a zip file of it to the phone, then tap Look for the folder again.";

/// How often the flow asks the system whether the player came back from the settings page with the permission, in seconds.
const ACCESS_POLL_SECS: f32 = 0.5;

/// What the check of a finished copy says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Verdict {
    /// Whether the copy can be played from.
    pub usable: bool,
    /// One line.
    pub headline: String,
    /// The details, one per line.
    pub lines: Vec<String>,
    /// The archives of the folder that could not be read (damaged, or cut short), by file name.
    pub damaged: Vec<String>,
}

/// The sentence a start shows when the app's own copy of the game's files was begun and not finished (T03-141).
pub(crate) const UNFINISHED_MESSAGE: &str =
    "The copy of the game's files was not finished. Continue?";

/// Whether `dir`, which the start would play from, is the app's own copy at `dest` and that copy was begun and not finished
/// (the marker of [`ss2_import::fs::UNFINISHED_MARKER`], or a piece an earlier try left).
pub(crate) fn is_unfinished_copy(dest: &Path, dir: &Path) -> bool {
    same_folder(dest, dir) && ss2_import::fs::copy_unfinished(dest)
}

/// Whether two paths name the same folder (equal, or equal once links and `..` are resolved).
pub(crate) fn same_folder(a: &Path, b: &Path) -> bool {
    a == b
        || matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(x), Ok(y)) if x == y)
}

/// Checks the folder the copy went into (runs on a worker thread).
pub(crate) type Validator = Arc<dyn Fn(&Path) -> Verdict + Send + Sync>;

/// The PC's install check on a folder: the one the wizard and `ss2-doctor` use.
pub(crate) fn system_validator() -> Validator {
    Arc::new(|dir: &Path| {
        let report = ss2_vfs::check_install(dir);
        let summary = ss2_vfs::summarize(&report);
        Verdict {
            usable: summary.usable,
            headline: summary.headline,
            lines: summary.lines,
            damaged: report
                .archives
                .iter()
                .filter(|a| a.error.is_some())
                .map(|a| a.name.clone())
                .collect(),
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
    /// No unpacked install was found: a worker looks for a ZIP file (T03-157), and the sentence is said when there is none.
    LookingForZip(Receiver<Option<Arc<dyn SourceTree>>>, &'static str),
    Copying {
        job: ImportJob,
        note: Option<String>,
        /// The sentences about the patch levels, once the plan is known (T03-150).
        patch: Option<Vec<String>>,
        /// How fast it goes, on the clock that began with it.
        pace: Pace,
        since: std::time::Instant,
    },
    Verifying(Receiver<Verdict>),
    /// The copy is accepted but the page that names the mods that were not copied waits for a tap (T03-150); the folder to open then.
    Held(PathBuf),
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
    /// Where an install is looked for in the main storage (T03-080); `None` when there is no such place.
    finder: Option<Finder>,
    zip_finder: Option<ZipFinder>,
    /// Whether `source` is a ZIP file that `zip_finder` found: its list of files is of that moment, so *Try again* looks again.
    found_zip: bool,
    /// The folder under check that the flow accepts when the check passes (the copy, or a folder found in place).
    check_dir: PathBuf,
    /// Whether the folder under check is one the player's own files are read from, where they are (a permission may be what is
    /// missing), and not the app's own copy (which needs none).
    in_place: bool,
    /// The time since the system was last asked about the permission.
    since_access_poll: f32,
    last_poll: Option<std::time::Instant>,
    /// What the copy that just finished did, kept until the check of it answers (T03-150): after the check passed it decides what the older copy
    /// loses ([`leftovers::clean_up`]). `None` for a folder used in place and for any copy that did not finish.
    finished: Option<(Arc<Plan>, CopyReport)>,
    /// The mods that were not copied, in one sentence, for the page that ends the copy (T03-150).
    mods_note: Option<String>,
    /// The copy the app had when the job began: what the page says about its patch level (T03-150).
    older: Option<PresentCopy>,
    /// No unfinished copy or piece was there when the job began (T03-150): only then does the page say that old files will be removed.
    started_clean: bool,
}

/// How far a copy is, for the log: `1.2 GB of 3.0 GB, in All_PC_01.gro`.
fn how_far(now: &Snapshot) -> String {
    format!(
        "{} of {}, in {}",
        format_bytes(now.bytes_done),
        format_bytes(now.bytes_total),
        now.current
    )
}

/// The sentence that names the mods that were not copied, for the page that ends the copy (T03-150); `None` when every mod was copied. At
/// most five are named, the others counted.
fn mods_not_copied(left: &[LeftMod]) -> Option<String> {
    if left.is_empty() {
        return None;
    }
    let mut parts: Vec<String> = left.iter().take(5).map(LeftMod::describe).collect();
    if left.len() > 5 {
        parts.push(format!("{} more", left.len() - 5));
    }
    Some(words::MODS_NOT_COPIED.replace("{mods}", &parts.join(", ")))
}

/// The sentence about the patch level of the copy the app has (T03-150).
fn copy_patch_line(copy: &PresentCopy) -> String {
    match &copy.patch {
        Some(level) => words::COPY_PATCH.replace("{level}", &level.to_string()),
        None => words::COPY_NO_PATCH.into(),
    }
}

/// The sentence sentences of the progress page about patch levels and about the old files that will go (T03-150).
fn patch_lines(
    plan: &Plan,
    older: Option<&PresentCopy>,
    dest: &Path,
    started_clean: bool,
) -> Vec<String> {
    let mut lines = vec![match patch::of_plan(plan) {
        Some(level) => words::FOLDER_PATCH.replace("{level}", &level.to_string()),
        None => words::FOLDER_NO_PATCH.into(),
    }];
    if let Some(copy) = older {
        lines.push(copy_patch_line(copy));
    }
    if started_clean
        && leftovers::find(plan, &FsDest::new(dest)).is_ok_and(|found| !found.is_empty())
    {
        lines.push(words::WILL_REMOVE.into());
    }
    lines
}

/// The sentence that says what a plan leaves behind: `Not copied, the engine does not read them: Bin (...), ...`. The mods that are
/// not copied (T03-061) come first in it, each with its reason: `InSamnity2 (a mod that needs program code this game cannot run)`.
fn left_behind(plan: &Plan) -> Option<String> {
    let all: Vec<String> = plan
        .mods_left
        .iter()
        .map(LeftMod::describe)
        .chain(
            plan.skipped
                .iter()
                .map(|s| format!("{} ({})", s.name, s.reason)),
        )
        .collect();
    if all.is_empty() {
        return None;
    }
    let mut parts: Vec<String> = all.iter().take(6).cloned().collect();
    if all.len() > 6 {
        parts.push(format!("{} more", all.len() - 6));
    }
    Some(format!(
        "Not copied, because the engine does not read them: {}.",
        parts.join(", ")
    ))
}

fn copy_view(
    folder: &str,
    snap: &ss2_import::Snapshot,
    pace: &Pace,
    note: Option<&String>,
    patch: &[String],
) -> CopyView {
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
        pace: pace.line(snap),
        current: snap.current.clone(),
        note: note.cloned(),
        patch: patch.to_vec(),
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
            finder: None,
            zip_finder: None,
            found_zip: false,
            check_dir: setup.dest.clone(),
            in_place: false,
            since_access_poll: 0.0,
            last_poll: None,
            finished: None,
            mods_note: None,
            older: None,
            started_clean: false,
        };
        flow.show_welcome();
        flow
    }

    /// Let the flow find an install in the main storage (a phone) when the player allows access or taps *Look again*.
    pub(crate) fn set_finder(&mut self, finder: Finder) {
        self.finder = Some(finder);
        self.show_welcome();
    }

    /// Let that look go on with ZIP files when there is no unpacked install (T03-157).
    pub(crate) fn set_zip_finder(&mut self, finder: ZipFinder) {
        self.zip_finder = Some(finder);
    }

    /// Look for a ZIP file with the game on a worker; `otherwise` is said on the welcome page when there is none.
    fn look_for_zip(&mut self, otherwise: &'static str) {
        let worker = self.zip_finder.clone().and_then(|find| {
            let (tx, rx) = channel();
            std::thread::Builder::new()
                .name("zip-finder".into())
                // Nobody listens any more when the player tapped Cancel.
                .spawn(move || drop(tx.send(find())))
                .ok()?;
            Some(rx)
        });
        match worker {
            Some(rx) => {
                self.screen.set_message(None);
                self.stage = Stage::LookingForZip(rx, otherwise);
                self.screen.show(ImportView::Reading {
                    folder: "*.zip".into(),
                });
            }
            None => self.welcome_with(otherwise),
        }
    }

    fn welcome_with(&mut self, message: &str) {
        self.show_welcome();
        self.screen.set_message(Some(message.into()));
    }

    /// Where the permission stands, as the screen shows it.
    fn access_state(&self) -> AccessState {
        match self.backend.all_files_access() {
            None => AccessState::NotApplicable,
            Some(false) => AccessState::Needed,
            Some(true) => AccessState::Granted,
        }
    }

    /// The language the screens speak in (T10-195).
    pub(crate) fn set_strings(&mut self, strings: ss2_ui::l10n::StringTable) {
        self.screen.set_strings(strings);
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
        let access = self.access_state();
        self.screen.set_access(access);
        if access == AccessState::Needed {
            // The permission comes first: no other sentence (an old error about a folder that cannot be read, say) above it.
            self.screen.set_message(None);
        }
        let unfinished = FsDest::new(&self.dest_dir).has_unfinished();
        self.finished = None;
        self.mods_note = None;
        // The patch level of the copy the app has, before the player copies again; an unfinished copy has none worth naming.
        let copy_line = (!unfinished)
            .then(|| patch::present_copy(&self.dest_dir))
            .flatten()
            .map(|copy| copy_patch_line(&copy));
        self.screen.set_copy_line(copy_line);
        self.screen.show(ImportView::Welcome {
            remembered,
            unfinished,
        });
    }

    /// Look in the main storage for the install and, when there is one, check it where it is (T03-080).
    fn rescan(&mut self) {
        self.finished = None;
        self.mods_note = None;
        match self.finder.clone().and_then(|find| find()) {
            // The app's own folder holding a copy that was cut off is not an install to play from.
            Some(dir)
                if same_folder(&dir, &self.dest_dir)
                    && ss2_import::fs::copy_unfinished(&self.dest_dir) =>
            {
                // The copy may have been one out of a ZIP file: then it goes on.
                self.look_for_zip(UNFINISHED_MESSAGE);
            }
            Some(dir) => {
                tracing::info!("an install was found in place at {}", dir.display());
                self.screen.set_message(None);
                let in_place = !same_folder(&dir, &self.dest_dir);
                self.verify_in(dir, in_place);
            }
            None => self.look_for_zip(NOT_FOUND_MESSAGE),
        }
    }

    fn fail(&mut self, message: String, hint: String, can_retry: bool) {
        tracing::warn!("game-data import: {message}");
        self.finished = None;
        self.mods_note = None;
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
        tracing::info!(
            "copying the game's files from \"{}\" to {}",
            source.label(),
            dir.display()
        );
        let free_dir = dir.clone();
        let dest = Arc::new(
            FsDest::new(dir).with_free_space(Box::new(move || backend.free_space(&free_dir))),
        );
        self.source = Some(source.clone());
        self.found_zip = false;
        self.finished = None;
        self.mods_note = None;
        // What the folder holds before this try writes anything: the copy's patch level, and whether an earlier try was cut off.
        self.older = patch::present_copy(&self.dest_dir);
        self.started_clean = !FsDest::new(&self.dest_dir).has_unfinished();
        match ImportJob::start(source.clone(), dest) {
            Ok(job) => {
                self.screen.show(ImportView::Reading {
                    folder: source.label(),
                });
                self.stage = Stage::Copying {
                    job,
                    note: None,
                    patch: None,
                    pace: Pace::default(),
                    since: std::time::Instant::now(),
                };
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
            ImportCommand::AllowAccess => match self.backend.request_all_files_access() {
                // The player is in the system's settings; `poll` sees the permission arrive.
                Ok(()) => self.since_access_poll = 0.0,
                Err(reason) => {
                    tracing::warn!("the all-files-access page did not open: {reason}");
                    self.screen.set_message(Some(
                        "The settings page did not open. Open Settings, Apps, this app, Permissions, Files and media, and allow all files; or choose a game folder below.".into(),
                    ));
                }
            },
            ImportCommand::Rescan => self.rescan(),
            ImportCommand::Retry if self.found_zip => self.look_for_zip(NOT_FOUND_MESSAGE),
            ImportCommand::Retry => match self.source.clone() {
                Some(source) => self.start_job(source),
                None => self.show_welcome(),
            },
            ImportCommand::Cancel => match &self.stage {
                Stage::Copying { job, .. } => job.cancel(),
                _ => self.show_welcome(),
            },
            ImportCommand::Back => self.show_welcome(),
            // The page that names the mods that were not copied was read: on to the game.
            ImportCommand::Proceed => {
                if let Stage::Held(dir) = &self.stage {
                    let dir = dir.clone();
                    self.stage = Stage::Accepted;
                    self.screen.show(ImportView::Done);
                    return FlowEvent::Accepted(dir);
                }
            }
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
            WelcomeWith(&'static str),
            Cancelled,
            Start(Arc<dyn SourceTree>),
            StartFound(Arc<dyn SourceTree>),
            Fail(String, String, bool),
            Refused(Verdict),
            FailWith(ImportError),
            Show(CopyView),
            Verify(Arc<Plan>, CopyReport),
            Accept,
        }
        // The player comes back from the settings page with the permission: look for the folder at once.
        if matches!(self.stage, Stage::Welcome)
            && self.screen.access() != AccessState::NotApplicable
        {
            let now = std::time::Instant::now();
            let dt = self
                .last_poll
                .replace(now)
                .map_or(0.0, |t| (now - t).as_secs_f32());
            self.since_access_poll += dt;
            if self.since_access_poll >= ACCESS_POLL_SECS {
                self.since_access_poll = 0.0;
                let state = self.access_state();
                if state != self.screen.access() {
                    self.screen.set_access(state);
                    if state == AccessState::Granted {
                        tracing::info!("the app may read all files now");
                        self.rescan();
                    }
                }
            }
        } else {
            self.last_poll = None;
        }
        let next = match &mut self.stage {
            Stage::Welcome | Stage::Held(_) | Stage::Accepted => Next::Nothing,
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
            Stage::LookingForZip(rx, otherwise) => match rx.try_recv() {
                Ok(Some(zip)) => Next::StartFound(zip),
                Ok(None) | Err(TryRecvError::Disconnected) => Next::WelcomeWith(otherwise),
                Err(TryRecvError::Empty) => Next::Nothing,
            },
            Stage::Copying {
                job,
                note,
                patch,
                pace,
                since,
            } => match job.state() {
                JobState::Reading => Next::Nothing,
                JobState::Copying { plan } => {
                    if note.is_none() {
                        *note = left_behind(&plan);
                    }
                    if patch.is_none() {
                        *patch = Some(patch_lines(
                            &plan,
                            self.older.as_ref(),
                            &self.dest_dir,
                            self.started_clean,
                        ));
                    }
                    let folder = self.source.as_ref().map_or_else(String::new, |s| s.label());
                    let now = job.progress();
                    pace.look(since.elapsed().as_secs_f64(), &now);
                    Next::Show(copy_view(
                        &folder,
                        &now,
                        pace,
                        note.as_ref(),
                        patch.as_deref().unwrap_or_default(),
                    ))
                }
                JobState::Finished { plan, report } => {
                    tracing::info!(
                        "the game's files are copied: {} copied, {} of them went on where they had stopped, {} were there; {} in {} s; {} mod(s) are in the copy",
                        report.copied,
                        report.continued,
                        report.resumed,
                        format_bytes(report.bytes_copied),
                        since.elapsed().as_secs(),
                        report.mods
                    );
                    // A mod must never fail the game's import, so what was left out is said here and by the progress page's note;
                    // choosing the folder again tries once more (T03-061).
                    for left in &report.mods_left {
                        tracing::warn!("a mod was not copied: {}", left.describe());
                    }
                    Next::Verify(plan, report)
                }
                JobState::Failed(error) => {
                    tracing::warn!("the copy stopped at {}", how_far(&job.progress()));
                    Next::FailWith(error)
                }
                JobState::Cancelled => {
                    tracing::info!("the copy was cancelled at {}", how_far(&job.progress()));
                    Next::Cancelled
                }
            },
            Stage::Verifying(rx) => match rx.try_recv() {
                Ok(verdict) if verdict.usable => Next::Accept,
                // The permission was taken away while the player's own folder was read: ask for it again, not an I/O error.
                // The app's own copy needs no permission, so its failed check is shown as it is (T03-141).
                Ok(_) if self.in_place && self.backend.all_files_access() == Some(false) => {
                    Next::Welcome
                }
                Ok(verdict) => Next::Refused(verdict),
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
            Next::WelcomeWith(message) => self.welcome_with(message),
            Next::Cancelled => {
                self.show_welcome();
                self.screen.set_message(Some(
                    "Cancelled. What is already copied is kept; choosing the folder again goes on from there."
                        .into(),
                ));
            }
            Next::Start(source) => self.start_job(source),
            Next::StartFound(zip) => {
                self.start_job(zip);
                self.found_zip = true;
            }
            Next::Fail(message, hint, retry) => self.fail(message, hint, retry),
            Next::Refused(verdict) => self.refuse(verdict),
            Next::FailWith(error) => self.fail_with(&error),
            Next::Show(view) => self.screen.show(ImportView::Copying(view)),
            Next::Verify(plan, report) => {
                self.mods_note = mods_not_copied(&report.mods_left);
                self.finished = Some((plan, report));
                self.verify();
            }
            Next::Accept => {
                // The copy is whole and passed the check: it is no longer "not finished" (T03-141). Not after a look that found
                // the older copy beside an import that was stopped (T03-164).
                if !self.in_place
                    && self.finished.is_some()
                    && let Err(e) = FsDest::new(&self.dest_dir).finish()
                {
                    tracing::warn!("the mark of an unfinished copy could not be removed: {e}");
                }
                self.take_leftovers_away();
                let dir = self.check_dir.clone();
                if let Some(note) = self.mods_note.take() {
                    // The mods that were not copied are named, and the page waits for a tap (T03-150): it would be gone in a frame otherwise.
                    self.stage = Stage::Held(dir);
                    self.screen.set_done_note(Some(note));
                    self.screen.show(ImportView::Done);
                    return FlowEvent::None;
                }
                self.stage = Stage::Accepted;
                self.screen.show(ImportView::Done);
                return FlowEvent::Accepted(dir);
            }
        }
        FlowEvent::None
    }

    /// The copy was accepted: take away what the older copy holds that the new source does not (T03-150, [`leftovers`]). Only for the app's own copy
    /// that this job just finished and the check passed; never for a folder used where it is, and never for a copy that did not finish.
    fn take_leftovers_away(&mut self) {
        let Some((plan, report)) = self.finished.take() else {
            return;
        };
        if self.in_place || !same_folder(&self.check_dir, &self.dest_dir) {
            return;
        }
        match leftovers::clean_up(&plan, &report, &FsDest::new(&self.dest_dir)) {
            Cleanup::Removed(names) if names.is_empty() => {
                tracing::info!("the older copy has nothing the source does not have");
            }
            Cleanup::Removed(names) => tracing::info!(
                "the older copy had {} file(s) the source does not have; they were taken away: {}",
                names.len(),
                names.join(", ")
            ),
            Cleanup::Kept(why) => {
                tracing::info!("nothing of the older copy was taken away: {}", why.text())
            }
        }
    }

    /// The check refused the folder: say why. When the folder is the app's own copy and the check names archives that could not
    /// be read, those copies are removed and the page offers to try again, which writes them anew (a finished file of the right
    /// size is otherwise skipped, so a damaged one would stay for ever).
    fn refuse(&mut self, verdict: Verdict) {
        // The sentences are said one by one, since the screen matches whole sentences (T10-195).
        let mut message = self.screen.say(&verdict.headline);
        for line in verdict.lines.iter().take(3) {
            message.push(' ');
            message.push_str(&self.screen.say(line.trim()));
        }
        if !self.in_place && !verdict.damaged.is_empty() {
            let removed = FsDest::new(&self.dest_dir).remove_damaged(&verdict.damaged);
            tracing::warn!(
                "the copy has damaged archives; {} removed to be copied again: {}",
                removed.len(),
                removed.join(", ")
            );
            if !removed.is_empty() {
                self.fail(
                    message,
                    format!(
                        "Tap Try again: {} will be copied once more. If it is damaged again, the file in your own install may be damaged: copy it again from the original.",
                        removed.join(", ")
                    ),
                    true,
                );
                return;
            }
        }
        self.fail(
            message,
            "This is not a complete install of the game. Check that every .gro file of your own Serious Sam 2 install is in the folder, and choose it again.".into(),
            false,
        );
    }

    /// The copy is whole: check it on a worker thread.
    fn verify(&mut self) {
        self.verify_in(self.dest_dir.clone(), false);
    }

    /// Check the folder `dir` as an install on a worker thread; when it passes the flow accepts that folder. `in_place` says it
    /// is the player's own folder read where it is, not the app's copy.
    fn verify_in(&mut self, dir: PathBuf, in_place: bool) {
        let (tx, rx) = channel();
        let validator = self.validator.clone();
        self.check_dir = dir.clone();
        self.in_place = in_place;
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
