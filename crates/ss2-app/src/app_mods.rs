//! The mod page (roadmap T13-007): "Select Mod" of the main menu (the original's `lnkSelectMod`, which opens its
//! `CMSModSelection` list). The page is the save list's screen (`ss2_ui::slot_screen`, mode `Mods`): a row for every mod of the
//! install with its name, on or off, and on the right what the mod's own files say.
//!
//! The original lists the mods, asks "Are you sure you want to change mods?" and restarts its module loading. SS2RS mounts its
//! files once, when it starts, so the page **saves the choice** (`mods.toml` of the configuration folder, [`crate::mod_choice`];
//! the install's `CurrentMod.txt` is not touched) and says that the game has to be started again for it to count. Several mods can
//! be on at once, the one turned on later wins (SS2RS's own rule, `docs/MOD_LOADING.md`). A mod with program code of its own cannot
//! be run here and cannot be turned on.

use std::path::PathBuf;

use ss2_ui::menu_skin::mods::DETAIL_COLUMNS;
use ss2_ui::slot_screen::{SlotEntry, SlotMode, SlotScreen};
use ss2_vfs::{InstalledMod, InstalledMods, ProblemKind, normalize_mod_id};

use super::App;

/// What the page keeps while it is open, and where the choice is saved.
#[derive(Default)]
pub(super) struct ModsPage {
    /// `mods.toml`, `None` when there is no configuration folder (the choice then cannot be kept).
    pub(super) store: Option<PathBuf>,
    /// The page that is open: what the install has and the choice as it stands now.
    open: Option<Open>,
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
    // What it needs must be there and run too.
    for needed in &m.requires {
        match installed.get(needed) {
            None => return Some(format!("it needs the mod {needed}, which is not installed")),
            Some(other) if other.id() != m.id() => {
                if let Some(why) = cannot_run_alone(other) {
                    return Some(format!("it needs the mod {needed}, and {why}"));
                }
            }
            Some(_) => {}
        }
    }
    None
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

/// The rows of the page: one per mod of the install (the base game is not one), sorted by name.
///
/// `enabled` is the saved choice, `running` the mods this run plays with.
pub(crate) fn entries(
    installed: &InstalledMods,
    enabled: &[String],
    running: &[String],
) -> Vec<SlotEntry> {
    let mut mods: Vec<&InstalledMod> = installed.mods.iter().filter(|m| !m.is_base()).collect();
    mods.sort_by_key(|m| m.info.name.to_lowercase());
    mods.into_iter()
        .map(|m| entry(installed, m, enabled, running))
        .collect()
}

fn entry(
    installed: &InstalledMods,
    m: &InstalledMod,
    enabled: &[String],
    running: &[String],
) -> SlotEntry {
    let id = m.id();
    let position = enabled.iter().position(|e| e == id);
    let (on, now) = (position.is_some(), running.iter().any(|r| r == id));
    let blocked = cannot_run(installed, m);
    let (right, status) = match (&blocked, on, now) {
        (Some(_), ..) => ("NOT RUN", "Cannot be turned on".to_owned()),
        (None, true, true) => ("ON", "On: running now".to_owned()),
        (None, true, false) => ("ON", "On: starts with the next start".to_owned()),
        (None, false, true) => ("OFF", "Off: stops with the next start".to_owned()),
        (None, false, false) => ("OFF", "Off".to_owned()),
    };
    let mut details = Vec::new();
    if let Some(author) = &m.info.author {
        details.extend(wrap(&format!("By {author}"), DETAIL_COLUMNS));
    }
    match &blocked {
        Some(why) => details.extend(wrap(&format!("Cannot run: {why}."), DETAIL_COLUMNS)),
        None => details.extend(wrap(
            "Data only: it changes the game's files, not its program.",
            DETAIL_COLUMNS,
        )),
    }
    let archives = m.archives.len();
    details.extend(wrap(
        &format!(
            "Mod file {id}.mod; {archives} archive{}.",
            if archives == 1 { "" } else { "s" }
        ),
        DETAIL_COLUMNS,
    ));
    if !m.requires.is_empty() {
        details.extend(wrap(
            &format!("Needs {} (turned on with it).", m.requires.join(", ")),
            DETAIL_COLUMNS,
        ));
    }
    if let (Some(at), true) = (position, enabled.len() > 1) {
        details.extend(wrap(
            &format!("Loaded {} of {}; a later mod wins.", at + 1, enabled.len()),
            DETAIL_COLUMNS,
        ));
    }
    let mut entry = SlotEntry::new(id, &m.info.name, "", &status);
    entry.age = right.to_owned();
    entry.details = details;
    entry
}

/// What the page says under its list: that the game has to be started again, or nothing.
pub(crate) fn restart_note(enabled: &[String], running: &[String]) -> Option<&'static str> {
    (enabled != running).then_some("Start the game again for this choice to take effect.")
}

impl App {
    /// "Select Mod" of the main menu: the list of the install's mods over the menu.
    pub(super) fn open_mods(&mut self) {
        let running = self.levels.mods().map(|m| m.ids()).unwrap_or_default();
        let dir = self.levels.mods().map(|m| m.dir.clone());
        let saved = self
            .mods_page
            .store
            .as_deref()
            .map(crate::mod_choice::load_saved)
            .unwrap_or_default();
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
        let mut screen = SlotScreen::new(SlotMode::Mods, entries(&installed, &enabled, &running));
        let command_line = self
            .levels
            .mods()
            .is_some_and(|m| m.choice == Some(ss2_vfs::ModChoice::CommandLine));
        if let Some(problem) = problem {
            screen.set_message(&problem);
        } else if command_line {
            screen.set_message("--mod chose the mods of this run; a choice here counts from the next start without it.");
        } else if let Some(note) = restart_note(&enabled, &running) {
            screen.set_message(note);
        }
        self.mods_page.open = Some(Open {
            installed,
            enabled,
            running,
        });
        self.slots = Some(screen);
    }

    /// The player chose mod `id` on the page: turn it on or off and keep the choice.
    pub(super) fn toggle_mod(&mut self, id: &str) {
        let Some(open) = self.mods_page.open.as_mut() else {
            return;
        };
        let id = normalize_mod_id(id);
        let Some(m) = open.installed.get(&id) else {
            return;
        };
        let mut message = None;
        if let Some(why) = cannot_run(&open.installed, m).filter(|_| !open.enabled.contains(&id)) {
            message = Some(format!("{} cannot be turned on: {why}.", m.info.name));
        } else if let Some(at) = open.enabled.iter().position(|e| *e == id) {
            open.enabled.remove(at);
        } else {
            open.enabled.push(id);
        }
        if message.is_none() {
            match self.mods_page.store.as_deref() {
                Some(store) => {
                    if let Err(e) = crate::mod_choice::save_choice(store, &open.enabled) {
                        tracing::warn!("cannot save the mod choice: {e}");
                        message = Some(format!("The choice could not be saved: {e}"));
                    }
                }
                None => message = Some("There is no folder to keep the choice in.".to_owned()),
            }
        }
        let message =
            message.or_else(|| restart_note(&open.enabled, &open.running).map(str::to_owned));
        let rows = entries(&open.installed, &open.enabled, &open.running);
        if let Some(screen) = &mut self.slots {
            screen.set_entries(rows);
            if let Some(text) = &message {
                screen.set_message(text);
            }
        }
    }
}

#[cfg(test)]
#[path = "app_mods_tests.rs"]
mod tests;
