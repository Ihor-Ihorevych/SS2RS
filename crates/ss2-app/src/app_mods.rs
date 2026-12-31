//! The mod page (roadmap T13-007): "Select Mod" of the main menu (the original's `lnkSelectMod`, which opens its
//! `CMSModSelection` list). The page is the save list's screen (`ss2_ui::slot_screen`, mode `Mods`): a row for every mod of the
//! install with its name, on or off, and on the right what the mod's own files say.
//!
//! The original lists the mods, asks "Are you sure you want to change mods?" and restarts its module loading. SS2RS **saves the
//! choice** (`mods.toml` of the profile's configuration folder, [`crate::mod_choice`]; the install's `CurrentMod.txt` is not
//! touched) and, when the page is left, mounts the install again with it, as a start does ([`App::switch_mods`]). Under `--mod`
//! the command line stays in force. Several mods can be on at once, a later one wins (SS2RS's own rule, `docs/MOD_LOADING.md`);
//! left and right move a mod in that order. A mod with program code of its own cannot be run here and cannot be turned on.

use std::path::PathBuf;

use ss2_render::{ImageHandle, Renderer};
use ss2_ui::l10n::StringTable;
use ss2_ui::menu_skin::mods::DETAIL_COLUMNS;
use ss2_ui::own_text;
use ss2_ui::slot_screen::{SlotEntry, SlotMode, SlotScreen};
use ss2_vfs::{InstalledMod, InstalledMods, ProblemKind, VfsPath, normalize_mod_id};

use super::{App, Phase};
use crate::level_session::GameData;
use crate::mod_choice::{ModChoiceInput, read_path};
use crate::play::Levels;

/// What the page keeps while it is open, and where the choice is saved.
#[derive(Default)]
pub(super) struct ModsPage {
    /// `mods.toml` of the profile in use, `None` when there is no configuration folder (the choice then cannot be kept).
    pub(super) store: Option<PathBuf>,
    /// The first profile's `mods.toml`, which a profile without its own reads.
    pub(super) shared: Option<PathBuf>,
    /// The saved choice that is mounted now (or was last tried); `None` when what runs was mounted without it (the
    /// wizard's new folder).
    applied: Option<Vec<String>>,
    /// The page that is open: what the install has and the choice as it stands now.
    open: Option<Open>,
}

impl ModsPage {
    /// The files of the choice at the start of a run, whose mods the run was started with.
    pub(super) fn set_stores(&mut self, (own, shared): (Option<PathBuf>, Option<PathBuf>)) {
        (self.store, self.shared) = (own, shared);
        self.applied = Some(self.saved().saved);
    }

    /// The saved choice as a start would take it.
    fn saved(&self) -> ModChoiceInput {
        let file = read_path(self.store.as_deref(), self.shared.as_deref());
        ModChoiceInput::new(None, file)
    }

    /// The picture of mod `id` of the open page, on the GPU.
    pub(super) fn picture(
        &self,
        renderer: &mut Renderer,
        levels: &Levels,
        id: &str,
    ) -> Option<ImageHandle> {
        let open = self.open.as_ref()?;
        let path = open.installed.get(id)?.info.thumbnail.clone()?;
        let dir = &levels.mods()?.dir;
        let own = ss2_vfs::read_mod_thumbnail(dir, &open.installed, id);
        let bytes = own.or_else(|| levels.vfs()?.read(&path).ok())?;
        upload_picture(renderer, &path, bytes)
    }
}

fn upload_picture(renderer: &mut Renderer, path: &VfsPath, bytes: Vec<u8>) -> Option<ImageHandle> {
    let mut one = ss2_vfs::MemoryVfs::new();
    one.insert(path.as_str(), bytes).ok()?;
    crate::loading_screen::upload(renderer, &one, &[path.as_str()])
}

struct Open {
    installed: InstalledMods,
    /// The ids that are on, in the order they were turned on.
    enabled: Vec<String>,
    /// The ids this run plays with.
    running: Vec<String>,
}

/// Why a mod cannot be turned on, if it cannot.
pub(crate) fn cannot_run(installed: &InstalledMods, m: &InstalledMod) -> Option<String> {
    let native = m.native_modules();
    if !native.is_empty() {
        return Some(format!(
            "it needs program code of its own ({}), which this game cannot run",
            native.join(", ")
        ));
    }
    if let Some(archive) = m.unreadable.first() {
        return Some(format!("its archive {archive} cannot be opened"));
    }
    if let Some(p) = installed
        .problems
        .iter()
        .find(|p| p.id == m.id() && p.kind == ProblemKind::UnreadableArchive)
    {
        return Some(p.message.clone());
    }
    // What it needs must be there and run too, and what that needs (T13-043).
    let mut needs: Vec<&String> = m.requires.iter().collect();
    let mut at = 0;
    while let Some(needed) = needs.get(at).copied() {
        at += 1;
        let Some(other) = installed.get(needed) else {
            return Some(format!("it needs the mod {needed}, which is not installed"));
        };
        if other.id() == m.id() {
            continue;
        }
        if let Some(why) = cannot_run_alone(other) {
            return Some(format!("it needs the mod {needed}, and {why}"));
        }
        for next in &other.requires {
            if !needs.contains(&next) {
                needs.push(next);
            }
        }
    }
    installed
        .plan(&[m.id().to_owned()])
        .is_err()
        .then(|| "it and the mods it needs need each other in a circle".to_owned())
}

/// Why a mod of which something is there is not among the install's mods (T13-043), for a row of its own; `None` for a problem that
/// the mod's own row tells, or that is not of one mod.
fn kept_out(installed: &InstalledMods, p: &ss2_vfs::ModProblem) -> Option<String> {
    if p.id.is_empty() || installed.get(&p.id).is_some() {
        return None;
    }
    match p.kind {
        ProblemKind::NoDescriptor => Some(format!("the folder Content has no file {}.mod", p.id)),
        ProblemKind::BadDescriptor => Some(format!("its .mod file cannot be read ({})", p.message)),
        ProblemKind::NoArchive => Some(format!(
            "there is no .gro archive with files directly in its folder Content/{}",
            p.id
        )),
        ProblemKind::BadNfo | ProblemKind::UnreadableArchive => None,
    }
}

/// [`cannot_run`] without looking at what the mod needs.
fn cannot_run_alone(m: &InstalledMod) -> Option<String> {
    let native = m.native_modules();
    if !native.is_empty() {
        return Some(format!(
            "that one has program code of its own ({}), which this game cannot run",
            native.join(", ")
        ));
    }
    m.unreadable
        .first()
        .map(|a| format!("its archive {a} cannot be opened"))
}

/// Break `text` into lines of at most `width` characters at the spaces (a longer word is cut).
pub(crate) fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let mut word = word;
        while word.chars().count() > width {
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            let cut: usize = word.chars().take(width).map(char::len_utf8).sum();
            lines.push(word[..cut].to_owned());
            word = &word[cut..];
        }
        if line.is_empty() {
            line = word.to_owned();
        } else if line.chars().count() + 1 + word.chars().count() <= width {
            line.push(' ');
            line.push_str(word);
        } else {
            lines.push(std::mem::replace(&mut line, word.to_owned()));
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// The load order `enabled` makes (with what its mods need pulled in); the mods that cannot run are left out.
pub(crate) fn load_order(installed: &InstalledMods, enabled: &[String]) -> Vec<String> {
    let can: Vec<String> = enabled
        .iter()
        .filter(|id| {
            installed
                .get(id)
                .is_some_and(|m| cannot_run(installed, m).is_none())
        })
        .cloned()
        .collect();
    match installed.plan(&can) {
        Ok(plan) => plan.ids().into_iter().map(str::to_owned).collect(),
        Err(_) => can,
    }
}

/// The choice with `id` one place earlier or `later` in the load order, `None` when it is at that end or not on.
/// `Some(Err)` when what the mods need does not allow it.
pub(crate) fn moved(
    installed: &InstalledMods,
    enabled: &[String],
    id: &str,
    later: bool,
) -> Option<Result<Vec<String>, ()>> {
    let order = load_order(installed, enabled);
    let mut next: Vec<String> = order.clone();
    next.retain(|m| enabled.contains(m));
    let at = next.iter().position(|m| m == id)?;
    let to = if later {
        at.checked_add(1).filter(|&to| to < next.len())?
    } else {
        at.checked_sub(1)?
    };
    next.swap(at, to);
    next.extend(enabled.iter().filter(|m| !order.contains(m)).cloned());
    Some(if load_order(installed, &next) == order {
        Err(())
    } else {
        Ok(next)
    })
}

/// The rows of the page: one per mod of the install (the base game is not one), the ones that are on first, in load order,
/// then the others by name.
///
/// `enabled` is the saved choice, `running` the mods this run plays with.
pub(crate) fn entries(
    installed: &InstalledMods,
    enabled: &[String],
    running: &[String],
    strings: &StringTable,
) -> Vec<SlotEntry> {
    let order = load_order(installed, enabled);
    let mut mods: Vec<&InstalledMod> = installed.mods.iter().filter(|m| !m.is_base()).collect();
    mods.sort_by_key(|m| {
        let at = order.iter().position(|id| id == m.id());
        (at.unwrap_or(order.len()), m.info.name.to_lowercase())
    });
    let mut rows: Vec<SlotEntry> = mods
        .into_iter()
        .map(|m| entry(installed, m, &order, running, strings))
        .collect();
    // T13-043: a mod that somebody put there and that cannot be loaded at all is listed too, with the reason.
    for p in &installed.problems {
        if let Some(why) = kept_out(installed, p)
            && rows.iter().all(|r| r.file != p.id)
        {
            let status = own_text::say(strings, "Cannot be turned on");
            let mut row = SlotEntry::new(&p.id, &p.id, "", &status);
            row.age = "NOT RUN".to_owned();
            let why = own_text::say(strings, &format!("Cannot run: {why}.")).into_owned();
            row.details = wrap(&why, DETAIL_COLUMNS);
            row.details.truncate(ss2_ui::menu_skin::mods::DETAIL_LINES);
            rows.push(row);
        }
    }
    rows
}

fn entry(
    installed: &InstalledMods,
    m: &InstalledMod,
    order: &[String],
    running: &[String],
    strings: &StringTable,
) -> SlotEntry {
    let id = m.id();
    let position = order.iter().position(|e| e == id);
    let (on, now) = (position.is_some(), running.iter().any(|r| r == id));
    let blocked = cannot_run(installed, m);
    let (right, status) = match (&blocked, on, now) {
        (Some(_), ..) => ("NOT RUN", "Cannot be turned on".to_owned()),
        (None, true, true) => ("ON", "On: running now".to_owned()),
        (None, true, false) => ("ON", "On: starts when you leave".to_owned()),
        (None, false, true) => ("OFF", "Off: stops when you leave".to_owned()),
        (None, false, false) => ("OFF", "Off".to_owned()),
    };
    // Each sentence is put into the language in force before it is broken into lines (T10-151).
    let said = |text: &str| wrap(&own_text::say(strings, text), DETAIL_COLUMNS);
    let mut details = Vec::new();
    if let Some(author) = &m.info.author {
        details.extend(said(&format!("By {author}")));
    }
    match &blocked {
        Some(why) => details.extend(said(&format!("Cannot run: {why}."))),
        None => details.extend(said(
            "Data only: it changes the game's files, not its program.",
        )),
    }
    if !m.requires.is_empty() {
        details.extend(said(&format!(
            "Needs {} (turned on with it).",
            m.requires.join(", ")
        )));
    }
    if let (Some(at), true) = (position, order.len() > 1) {
        details.extend(said(&format!(
            "Loaded {} of {}; a later mod wins.",
            at + 1,
            order.len()
        )));
    }
    let archives = m.archives.len();
    details.extend(said(&if archives == 1 {
        format!("Mod file {id}.mod; 1 archive.")
    } else {
        format!("Mod file {id}.mod; {archives} archives.")
    }));
    let picture = if m.info.thumbnail.is_some() { id } else { "" };
    let status = own_text::say(strings, &status);
    let mut entry = SlotEntry::new(id, &m.info.name, picture, &status);
    entry.age = right.to_owned();
    entry.details = details;
    entry
}

/// Add to the rows of the mods in `order` how their files meet the other mods' (T13-001c): how many files another mod has
/// too and whose copy is seen. Nothing with one mod or none, or when the archives cannot be read.
fn add_conflicts(
    rows: &mut [SlotEntry],
    dir: &std::path::Path,
    installed: &InstalledMods,
    order: &[String],
    strings: &StringTable,
) {
    if order.len() < 2 {
        return;
    }
    let report = installed
        .plan(order)
        .map_err(|e| e.to_string())
        .and_then(|plan| ss2_vfs::overlay_report(dir, installed, &plan).map_err(|e| e.to_string()));
    let report = match report {
        Ok(report) => report,
        Err(e) => {
            tracing::warn!("cannot compare the mods' files: {e}");
            return;
        }
    };
    for overlay in &report.mods {
        let Some(row) = rows.iter_mut().find(|r| r.file == overlay.id) else {
            continue;
        };
        let (won, lost) = (overlay.won_against_other_mods, overlay.lost_to_other_mods);
        let text = if won + lost == 0 {
            "It shares no file with another mod.".to_owned()
        } else {
            format!("Files other mods have too: {won} won, {lost} lost.")
        };
        // Under the place in the load order, above what a picture may cut off: the line that names the mod's file.
        let file = format!("{}.mod", overlay.id);
        let at = row.details.iter().position(|l| l.contains(&file));
        let at = at.unwrap_or(row.details.len());
        let text = own_text::say(strings, &text);
        row.details.splice(at..at, wrap(&text, DETAIL_COLUMNS));
    }
}

/// What the page says under its list when the choice (its load order) is not what runs: when it will.
pub(crate) fn pending_note(
    order: &[String],
    running: &[String],
    command_line: bool,
) -> Option<&'static str> {
    (order != running).then_some(if command_line {
        "--mod chose the mods of this run; this choice counts from the next start without it."
    } else {
        "The mods change when you leave this page."
    })
}

impl App {
    /// Whether `--mod` chose the mods of this run, which then stay.
    fn mods_from_command_line(&self) -> bool {
        self.levels
            .mods()
            .is_some_and(|m| m.choice == Some(ss2_vfs::ModChoice::CommandLine))
    }

    /// "Select Mod" of the main menu: the list of the install's mods over the menu.
    pub(super) fn open_mods(&mut self) {
        let running = self.levels.mods().map(|m| m.ids()).unwrap_or_default();
        let dir = self.levels.mods().map(|m| m.dir.clone());
        let file = read_path(
            self.mods_page.store.as_deref(),
            self.mods_page.shared.as_deref(),
        );
        // Nothing saved yet: the page starts from what runs (the install's own selection).
        let saved = match file.filter(|f| crate::mod_choice::is_a_choice(f)) {
            Some(file) => crate::mod_choice::load_saved(file),
            None => running.clone(),
        };
        let scanned = dir
            .filter(|d| !d.as_os_str().is_empty())
            .map(ss2_vfs::scan_installed_mods);
        let (installed, problem) = match scanned {
            Some(Ok(found)) => (found, None),
            Some(Err(e)) => (
                InstalledMods::default(),
                Some(format!("Cannot list the mods: {e}")),
            ),
            None => (InstalledMods::default(), None),
        };
        // A mod that is saved and no longer there is dropped from the choice shown.
        let enabled: Vec<String> = saved
            .into_iter()
            .filter(|id| installed.get(id).is_some())
            .collect();
        let order = load_order(&installed, &enabled);
        let mut rows = entries(&installed, &enabled, &running, self.hud.strings());
        if let Some(mods) = self.levels.mods() {
            add_conflicts(&mut rows, &mods.dir, &installed, &order, self.hud.strings());
        }
        let mut screen = SlotScreen::new(SlotMode::Mods, rows);
        if let Some(problem) = problem {
            screen.set_message(&problem);
        } else if let Some(note) = pending_note(&order, &running, self.mods_from_command_line()) {
            screen.set_message(note);
        }
        self.mods_page.open = Some(Open {
            installed,
            enabled,
            running,
        });
        self.slots_picture = None;
        self.slots = Some(screen);
    }

    /// The player chose mod `id` on the page: turn it on or off and keep the choice.
    pub(super) fn toggle_mod(&mut self, id: &str) {
        let Some(open) = self.mods_page.open.as_ref() else {
            return;
        };
        let id = normalize_mod_id(id);
        let Some(m) = open.installed.get(&id) else {
            return;
        };
        let mut enabled = open.enabled.clone();
        if let Some(why) = cannot_run(&open.installed, m).filter(|_| !enabled.contains(&id)) {
            let message = format!("{} cannot be turned on: {why}.", m.info.name);
            self.show_choice(&id, None, Some(message));
        } else if let Some(at) = enabled.iter().position(|e| *e == id) {
            enabled.remove(at);
            let needed = load_order(&open.installed, &enabled).contains(&id);
            let message = needed.then(|| format!("{} stays: another mod needs it.", m.info.name));
            self.show_choice(&id, Some(enabled), message);
        } else if load_order(&open.installed, &enabled).contains(&id) {
            // On only because another mod needs it: there is nothing to turn.
            let message = format!("{} stays: another mod needs it.", m.info.name);
            self.show_choice(&id, None, Some(message));
        } else {
            enabled.push(id.clone());
            self.show_choice(&id, Some(enabled), None);
        }
    }

    /// Left or right on the page: load mod `id` earlier or `later`.
    pub(super) fn move_mod(&mut self, id: &str, later: bool) {
        let Some(open) = self.mods_page.open.as_ref() else {
            return;
        };
        match moved(&open.installed, &open.enabled, id, later) {
            Some(Ok(enabled)) => self.show_choice(id, Some(enabled), None),
            Some(Err(())) => {
                let message = "A mod is loaded after the mods it needs.".to_owned();
                self.show_choice(id, None, Some(message));
            }
            None => {}
        }
    }

    /// Keep the `enabled` choice (when it changed) and show the rows anew, the focus on `id`.
    fn show_choice(&mut self, id: &str, enabled: Option<Vec<String>>, mut message: Option<String>) {
        let command_line = self.mods_from_command_line();
        let store = self.mods_page.store.clone();
        let Some(open) = self.mods_page.open.as_mut() else {
            return;
        };
        if let Some(enabled) = enabled {
            open.enabled = enabled;
            match store {
                Some(store) => {
                    if let Err(e) = crate::mod_choice::save_choice(&store, &open.enabled) {
                        tracing::warn!("cannot save the mod choice: {e}");
                        message = Some(format!("The choice could not be saved: {e}"));
                    }
                }
                None => message = Some("There is no folder to keep the choice in.".to_owned()),
            }
        }
        let order = load_order(&open.installed, &open.enabled);
        let message = message
            .or_else(|| pending_note(&order, &open.running, command_line).map(str::to_owned));
        let mut rows = entries(
            &open.installed,
            &open.enabled,
            &open.running,
            self.hud.strings(),
        );
        if let Some(mods) = self.levels.mods() {
            add_conflicts(
                &mut rows,
                &mods.dir,
                &open.installed,
                &order,
                self.hud.strings(),
            );
        }
        if let Some(screen) = &mut self.slots {
            screen.set_entries(rows);
            screen.focus_file(id);
            if let Some(text) = &message {
                screen.set_message(text);
            }
        }
    }

    /// The wizard opened another folder, without any mods: mount the chosen ones, as a start would.
    pub(super) fn mods_of_new_folder(&mut self) {
        self.mods_page.applied = None;
        match self.switch_mods() {
            Ok(notices) => notices.iter().for_each(|n| tracing::warn!("{n}")),
            Err(e) => tracing::warn!("the mods could not be mounted: {e}"),
        }
    }

    /// "Back" on the page: the chosen mods are mounted now. The page stays, with the reason, when that did not work; the next
    /// "back" closes it.
    pub(super) fn leave_mods(&mut self) {
        let problem = match self.switch_mods() {
            Ok(notices) if notices.is_empty() => {
                self.close_slots();
                return;
            }
            Ok(notices) => notices.join(" "),
            Err(e) => format!("The mods could not be changed: {e}"),
        };
        tracing::warn!("{problem}");
        self.open_mods();
        if let Some(screen) = &mut self.slots {
            screen.set_message(&problem);
        }
    }

    /// Mount the install again with the saved choice, when that changes what runs and nothing is being played or shared:
    /// what a start does, from the menu. The notices of the start (a mod that was refused) come back.
    ///
    /// # Errors
    /// When the install cannot be mounted; the old files stay in use.
    pub(super) fn switch_mods(&mut self) -> Result<Vec<String>, String> {
        let playing = matches!(self.phase, Some(Phase::Playing(_) | Phase::Loading(_)));
        let shared = self.coop.is_some() || self.dedicated.is_some();
        if playing || shared || self.mods_from_command_line() {
            return Ok(Vec::new());
        }
        let Some((dir, running)) = self.levels.mods().map(|m| (m.dir.clone(), m.ids())) else {
            return Ok(Vec::new());
        };
        let choice = self.mods_page.saved();
        if dir.as_os_str().is_empty() || self.mods_page.applied.as_ref() == Some(&choice.saved) {
            return Ok(Vec::new());
        }
        self.mods_page.applied = Some(choice.saved.clone());
        // The same mods in the same order (turned on and off again): nothing to do.
        if !choice.saved.is_empty() {
            let installed = ss2_vfs::scan_installed_mods(&dir).map_err(|e| e.to_string())?;
            let wanted: Vec<String> = choice
                .saved
                .iter()
                .filter(|id| *id != ss2_vfs::BASE_MOD_ID)
                .cloned()
                .collect();
            if installed.plan(&wanted).is_ok_and(|p| p.ids() == running) {
                return Ok(Vec::new());
            }
        }
        let game = GameData::open_with_mods(&dir, &choice)?;
        let notices = game.mods().notices.clone();
        self.use_levels(Levels::new(Some(game)));
        if matches!(self.phase, Some(Phase::Picking(_))) {
            self.phase = Some(Phase::Picking(self.new_picker()));
        }
        self.menu.open_main();
        Ok(notices)
    }
}

#[cfg(test)]
#[path = "app_mods_tests.rs"]
mod tests;
