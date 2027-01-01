//! Saving in the single-player campaign (T10-045): the quick save and load of the original's keys
//! (F6, F9) and of the pause menu, the autosave as a level starts, and "Continue" on the main menu.
//!
//! A load goes the way a level start does and then lays the saved game over the fresh level
//! ([`PlaySession::load_state`]). The saves are files of our own in the platform's save folder.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::level_records::LevelRecords;
use ss2_game::campaign::PlayerCarry;
use ss2_game::play::{PlaySession, ReadState};
use ss2_game::rules::GameMode as _;
use ss2_game::save_game::{SaveDraft, SaveGame, SaveInfo, SaveProgress, SaveTotals};
use ss2_game::weapon_switch::PlayerWeapons;
use ss2_ui::slot_screen::SlotMode;

use super::{App, Phase, Playing, Scene};

/// The file F6 writes and F9 reads.
pub(crate) const QUICK_SAVE: &str = "quicksave.ss2save";
/// The extension of every save's file.
pub(crate) const SAVE_EXTENSION: &str = "ss2save";
/// The file written as a level starts.
pub(crate) const AUTO_SAVE: &str = "autosave.ss2save";
/// The file written as the app goes to the background (T03-127).
pub(crate) const LEFT_OFF_SAVE: &str = "left_off.ss2save";
/// What a co-op host's game writes where a single player's writes [`AUTO_SAVE`] (T09-912): the campaign's own automatic
/// save is not taken over by a game of a team.
pub(crate) const COOP_AUTO_SAVE: &str = "coop_autosave.ss2save";
/// What a co-op host's game writes where a single player's writes [`LEFT_OFF_SAVE`].
pub(crate) const COOP_LEFT_OFF_SAVE: &str = "coop_left_off.ss2save";
/// What F6 writes, and F9 reads first, in a game this machine hosts (T09-952).
pub(crate) const COOP_QUICK_SAVE: &str = "coop_quicksave.ss2save";
/// What a level of "Custom Level" writes where the campaign writes [`LEFT_OFF_SAVE`] (T09-920).
pub(crate) const CUSTOM_LEFT_OFF_SAVE: &str = "custom_left_off.ss2save";
/// Written when a campaign ends (T09-912): it holds the id of the level the end came in, and its date is the end's. A save
/// of that level made before it is a save of the dead boss's arena, which "Continue" no longer offers.
pub(crate) const CAMPAIGN_END: &str = "campaign_end.txt";

/// Seconds a "Game saved" line stays.
const NOTE_SECONDS: f32 = 2.0;
/// Seconds a line about a save that went wrong stays.
const PROBLEM_SECONDS: f32 = 6.0;

/// Why there is no save at a moment that has none (see [`can_save`]).
const NOT_NOW: &str = "not now";

/// The game `playing` is at.
fn save_of(playing: &Playing, name: &str, mods: Vec<String>) -> SaveDraft {
    let info = SaveInfo {
        level_id: playing.level_id.clone(),
        level_name: playing.name.clone(),
        name: name.to_string(),
        carry: None,
        team: playing.seat_weapons.team(),
        difficulty: Some(playing.session.game_mode().rules().difficulty()),
        progress: Some(SaveProgress::of(&playing.session)),
        mods,
        totals: None,
        debris: playing.debris.pieces().to_vec(),
        spoken: playing.said.open(),
        ..SaveInfo::default()
    };
    SaveDraft::of(info, &playing.session, playing.weapons.as_ref())
}

/// Why a joined player cannot save or load (T08-022c).
pub(super) const ONLY_THE_HOST: &str = "only the host can do that in a co-op game";

/// Whether the level is at a point a save can come back to: not with the player dead, nor on the
/// way out of the level.
fn can_save(playing: &Playing) -> bool {
    playing.session.vitals().is_alive()
        && !playing.session.game_over()
        && !playing.exit_taken
        && playing.the_end <= 0.0
}

/// Lay `save` over the level just started: its session and, if it has them, its weapons.
pub(super) fn apply_save(
    save: SaveGame,
    state: ReadState,
    session: &mut PlaySession,
    weapons: &mut Option<PlayerWeapons>,
    combo_weapons: bool,
) -> Result<(), String> {
    session
        .lay_state(state)
        .map_err(|e| save.explain(e).to_string())?;
    if weapons.is_some()
        && let Some(mut saved) = save.weapons
    {
        saved.set_combo_weapons(combo_weapons);
        *weapons = Some(saved);
    }
    Ok(())
}

/// What to tell the player when a save was made with other mods than the game now runs (T13-001b): `None` when they are the
/// same. A save loads either way, since the mods may only add; the line says what to expect.
pub(crate) fn other_mods_text(saved: &[String], now: &[String]) -> Option<String> {
    if saved == now {
        return None;
    }
    let list = |mods: &[String]| {
        if mods.is_empty() {
            "no mods".to_string()
        } else {
            mods.join(", ")
        }
    };
    Some(format!(
        "This game was saved with {} and is loaded with {}. It may not play as it did.",
        list(saved),
        list(now)
    ))
}

/// Whether the header of the save at `path` (or of its backup, which a load takes then) reads and is of a layout this build
/// loads: a file that fails it cannot be "Continue"d.
fn header_reads(path: &Path) -> Option<SaveInfo> {
    SaveInfo::read_or_backup(path)
        .ok()
        .filter(|info| info.check_format().is_ok())
}

/// The level the campaign ended in and when, if it has ended since the folder's saves were made (T09-912).
fn campaign_end(dir: &Path) -> Option<(SystemTime, String)> {
    let path = dir.join(CAMPAIGN_END);
    let when = std::fs::metadata(&path).ok()?.modified().ok()?;
    let level = std::fs::read_to_string(&path).ok()?;
    Some((when, level.trim().to_string()))
}

/// The saves "Continue" may load, newest first (T09-912): not a co-op game's own automatic and quick saves (a team's game is resumed
/// by hosting it again, not by "Continue"), and not a save of the level a finished campaign ended in that was made before
/// its end. What a player saved himself is never removed, only not offered here; the load list still has it. With
/// `readable` only those whose header reads (or whose backup's does), the ones "Continue" is offered for; without, the
/// others too, for a load that goes past them. The headers are read as the iterator is asked for them.
fn offered_saves(dir: PathBuf, readable: bool) -> impl Iterator<Item = PathBuf> {
    crate::save_writer::flush();
    let end = campaign_end(&dir);
    let mut found: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|path| path.extension().is_some_and(|x| x == SAVE_EXTENSION))
        .filter(|path| {
            let name = path.file_name().and_then(|n| n.to_str());
            ![COOP_AUTO_SAVE, COOP_LEFT_OFF_SAVE, COOP_QUICK_SAVE]
                .map(Some)
                .contains(&name)
        })
        .filter_map(|path| {
            let written = std::fs::metadata(&path).ok()?.modified().ok()?;
            Some((written, path))
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    found.into_iter().filter_map(move |(written, path)| {
        let info = header_reads(&path);
        if readable && info.is_none() {
            return None;
        }
        let dead_arena = info.is_some_and(|info| {
            end.as_ref().is_some_and(|(ended, level)| {
                written <= *ended && info.level_id.eq_ignore_ascii_case(level)
            })
        });
        (!dead_arena).then_some(path)
    })
}

/// The save at `path` was damaged and the one before it is being loaded: said when its level is played.
fn tell_of_backup(path: &Path) {
    crate::save_writer::report(
        path,
        "The saved game is damaged. The one before it was loaded.".to_string(),
    );
}

impl App {
    /// The mods of a save's stamp that count when it is compared with this run's mods (T13-042): 0.1.3 could play with a mod that has
    /// no files in the install (only a descriptor in the game's patches) and stamped its saves with it, which is not a mod anybody
    /// can run now, so it is left out of the list. A mod that is gone stays in it.
    pub(crate) fn saved_mods_that_count(&self, saved: &[String]) -> Vec<String> {
        let Some(dir) = self.levels.mods().map(|m| m.dir.clone()) else {
            return saved.to_vec();
        };
        let empty = ss2_vfs::scan_installed_mods(&dir)
            .map(|found| found.without_files)
            .unwrap_or_default();
        saved
            .iter()
            .filter(|id| !empty.contains(id))
            .cloned()
            .collect()
    }

    /// The ids of the mods this run plays with, in load order: what a save is stamped with (T13-001b).
    fn mod_ids(&self) -> Vec<String> {
        self.levels
            .mods()
            .map(crate::mod_choice::ModsInUse::ids)
            .unwrap_or_default()
    }

    fn save_path(&self, name: &str) -> Option<PathBuf> {
        self.save_dir.as_ref().map(|dir| dir.join(name))
    }

    /// The saves "Continue" may load, newest first: the save written last (quick, automatic or a slot) that can be read
    /// ([`offered_saves`]).
    pub(super) fn continue_saves(&self) -> impl Iterator<Item = PathBuf> + use<> {
        offered_saves(self.save_dir.clone().unwrap_or_default(), true)
    }

    /// The file of the automatic save at a level's start: a co-op host's game has its own, not the single player's
    /// (T09-912).
    fn auto_file(&self) -> &'static str {
        if self.hosting_coop() {
            COOP_AUTO_SAVE
        } else {
            AUTO_SAVE
        }
    }

    /// The file F6 writes, by the same rule (T09-952).
    pub(super) fn quick_file(&self) -> &'static str {
        if self.hosting_coop() {
            COOP_QUICK_SAVE
        } else {
            QUICK_SAVE
        }
    }

    /// The file of the save as the player leaves the game ([`Self::save_where_left_off`]), by the same rule.
    fn left_off_file(&self) -> &'static str {
        if self.hosting_coop() {
            COOP_LEFT_OFF_SAVE
        } else if self.custom_run {
            CUSTOM_LEFT_OFF_SAVE
        } else {
            LEFT_OFF_SAVE
        }
    }

    /// The saves nobody asked for, of the game that is played (a host's or a single player's): the campaign's end
    /// removes them (T09-269). A level of "Custom Level" played to the end has no automatic save, and the campaign's is
    /// not its own to remove (T09-912).
    pub(super) fn automatic_saves(&self) -> impl Iterator<Item = PathBuf> {
        let automatic = (!self.custom_run).then(|| self.auto_file());
        automatic
            .into_iter()
            .chain([self.left_off_file()])
            .filter_map(|file| self.save_path(file))
    }

    /// The campaign has ended in the level `level`: "Continue" no longer offers what was saved there before (T09-912).
    pub(super) fn mark_campaign_end(&self, level: &str) {
        if let Some(path) = self.save_path(CAMPAIGN_END) {
            // Best effort: without the note "Continue" offers that save as it did before.
            if let Err(e) = std::fs::write(&path, level) {
                tracing::warn!(path = %path.display(), "cannot note the campaign's end: {e}");
            }
        }
    }

    /// Offer "Continue" on the main menu if there is a save, and make "New Game" ask first if it would replace the
    /// campaign's automatic save.
    pub(super) fn refresh_continue(&mut self) {
        let can = self.continue_saves().next().is_some();
        self.menu.set_can_continue(can);
        let replaces = self
            .save_path(AUTO_SAVE)
            // Also one of a newer version, which this one cannot continue: the player can, with that version.
            .is_some_and(|path| SaveInfo::read_or_backup(&path).is_ok());
        self.menu.set_replaces_autosave(replaces);
    }

    /// A short line on the HUD, and in the log.
    pub(super) fn note(&mut self, text: &str) {
        tracing::info!("{text}");
        let said = ss2_ui::own_text::say(self.hud.strings(), text).into_owned();
        self.hud.note(&said, NOTE_SECONDS);
    }

    /// Write the game into the file `file` of the save folder, listed under `name` (empty: by its file name).
    pub(super) fn write_save(&mut self, file: &str, name: &str) -> Result<(), String> {
        self.write_save_with(file, name, false)
    }

    /// [`Self::write_save`]; with `later` the packing and the file are left to a thread (`save_writer`), and whatever
    /// reads the folder waits for it.
    pub(super) fn write_save_with(
        &mut self,
        file: &str,
        name: &str,
        later: bool,
    ) -> Result<(), String> {
        if self.is_coop_client() {
            return Err(ONLY_THE_HOST.to_string());
        }
        let path = self
            .save_path(file)
            .ok_or_else(|| "there is no save folder".to_string())?;
        let Some(Phase::Playing(playing)) = &self.phase else {
            return Err("no level is being played".to_string());
        };
        if !can_save(playing) {
            return Err(NOT_NOW.to_string());
        }
        let mut save = save_of(playing, name, self.mod_ids());
        // T09-920: a load goes on as what the game was. A team's game is not one of a single player's.
        save.info.custom = (!self.hosting_coop()).then_some(self.custom_run);
        // T10-155: what the lists tell over all levels.
        let session = &playing.session;
        let (seconds, score) = session.chapter_statistics();
        let now = SaveProgress::of(session);
        let (level, dir) = (playing.level_id.clone(), self.save_dir.clone());
        let add_totals = move |info: &mut SaveInfo| {
            info.totals = dir.map(|dir| {
                LevelRecords::load(&dir).totals(
                    &level,
                    SaveTotals { seconds, score },
                    SaveTotals {
                        seconds: now.seconds,
                        score: now.score,
                    },
                )
            });
        };
        if later {
            // T08-022c: the state is encoded by the thread, from the copy the frame took.
            crate::save_writer::write_later(save, add_totals, path.clone());
        } else {
            add_totals(&mut save.info);
            let save = save.finish().map_err(|e| e.to_string())?;
            save.write(&path).map_err(|e| e.to_string())?;
        }
        tracing::info!(path = %path.display(), later, "game saved");
        // The original shows "Saving..." for a second at every save, a chapter's automatic one included.
        self.hud.saving();
        if later {
            // The save is on its way: "Continue" needs no look at the folder.
            self.menu.set_can_continue(true);
        } else {
            self.refresh_continue();
        }
        Ok(())
    }

    /// F6 and "Save Game".
    pub(super) fn quick_save(&mut self) {
        // T10-212: nor behind the loading screen: the level's first moment took the place of the save the player had.
        if self.level_end.is_some()
            || self.entering()
            || !matches!(self.phase, Some(Phase::Playing(_)))
        {
            return;
        }
        // T03-098: packed and written by the save thread, as the automatic one is: on the frame a save of a few
        // megabytes held it for tens of milliseconds.
        match self.write_save_with(self.quick_file(), "", true) {
            Ok(()) => {}
            Err(e) => self.note(&format!("Cannot save: {e}")),
        }
    }

    /// As a level starts.
    pub(super) fn autosave(&mut self) {
        // T09-912: a level picked on its own is not the campaign: it does not take over the campaign's automatic save.
        // T10-077: a client's own campaign is not where the host's game is.
        if self.save_dir.is_some()
            && !self.custom_run
            && !self.is_coop_client()
            && let Err(e) = self.write_save_with(self.auto_file(), "", true)
        {
            tracing::warn!("no autosave: {e}");
            if e != NOT_NOW {
                self.save_problem(&format!("The game was not saved: {e}"));
            }
        }
    }

    /// As the app goes to the background, which only a phone does (T03-127): the system may close it there at any moment
    /// for its memory, and the player would be back at the level's start. Not over the automatic save: the player may
    /// have left at a hopeless moment. "Continue" finds it, as the save written last.
    pub(super) fn save_where_left_off(&mut self) {
        if self.save_dir.is_none()
            || self.is_coop_client()
            || self.level_end.is_some()
            || !matches!(self.phase, Some(Phase::Playing(_)))
        {
            return;
        }
        match self.write_save_with(self.left_off_file(), "", true) {
            Ok(()) => {}
            Err(e) if e == NOT_NOW => {}
            Err(e) => self.save_problem(&format!("The game was not saved: {e}")),
        }
    }

    /// Tell the player on the HUD what went wrong with a save.
    pub(super) fn save_problem(&mut self, text: &str) {
        tracing::warn!("{text}");
        let said = ss2_ui::own_text::say(self.hud.strings(), text).into_owned();
        self.hud.note(&said, PROBLEM_SECONDS);
    }

    /// Tell the player what the save writer reported, once a level is being played.
    pub(super) fn tell_save_problems(&mut self) {
        if !self.is_playing() {
            return;
        }
        // T13-001b: a mod that was asked for and could not be started.
        for text in crate::mod_choice::untold_notices(self.levels.mods()) {
            self.save_problem(&text);
        }
        let Some(dir) = &self.save_dir else {
            return;
        };
        let problems = crate::save_writer::take_problems(dir);
        if problems.is_empty() {
            return;
        }
        for text in problems {
            self.save_problem(&text);
        }
        // "Continue" was offered for a save that may not be there.
        self.refresh_continue();
    }

    /// As a level is finished (T09-578): the automatic save becomes the start of the level `id`
    /// with what the player carries out, as the original's chapter save of a last chapter names
    /// the next level.
    pub(super) fn autosave_next_level(&mut self, id: &str, carry: PlayerCarry) {
        // T09-912: as at a level's start, a level picked on its own leaves the campaign's save alone.
        if self.custom_run {
            return;
        }
        let Some(path) = self.save_path(self.auto_file()) else {
            return;
        };
        crate::save_writer::flush();
        let name = self.levels.entries().into_iter().find(|e| e.id == id);
        let save = SaveGame {
            info: SaveInfo {
                level_id: id.to_string(),
                level_name: name.map_or_else(|| id.to_string(), |e| e.label),
                name: String::new(),
                carry: Some(carry),
                team: self.pending_team.clone(),
                difficulty: Some(match &self.phase {
                    Some(Phase::Playing(p)) => p.session.game_mode().rules().difficulty(),
                    _ => self.game.gameplay.difficulty,
                }),
                progress: None,
                mods: self.mod_ids(),
                // The level just left has its record, the one to come has nothing yet.
                totals: self.save_dir.as_deref().map(|dir| {
                    let none = SaveTotals::default();
                    LevelRecords::load(dir).totals(id, none, none)
                }),
                debris: Vec::new(),
                custom: (!self.hosting_coop()).then_some(false),
                ..SaveInfo::default()
            },
            weapons: None,
            state: Vec::new(),
        };
        match save.write(&path) {
            Ok(()) => self.refresh_continue(),
            // Told when the next level is played.
            Err(e) => {
                crate::save_writer::report(&path, format!("The next level was not saved: {e}"));
            }
        }
    }

    /// Read the save at `path` and start loading its level. The game being played stays if it
    /// cannot be read.
    pub(super) fn load_save(&mut self, path: Option<PathBuf>) -> Result<(), String> {
        // T08-022c: a client's own save would take it out of the host's game.
        if self.is_coop_client() {
            return Err(ONLY_THE_HOST.to_string());
        }
        crate::save_writer::flush();
        let path = path
            .filter(|path| path.is_file())
            .ok_or_else(|| "there is no saved game".to_string())?;
        let (mut save, from_backup) = SaveGame::read_or_backup(&path).map_err(|e| e.to_string())?;
        let id = save.info.level_id.clone();
        // T09-920: a save says whether it is of a custom level. T09-912: one of an older build does not: a game of the campaign's
        // automatic saves is the campaign again, and any other keeps a custom level's run as it was.
        let of_campaign = path
            .file_name()
            .is_some_and(|n| n == AUTO_SAVE || n == LEFT_OFF_SAVE);
        // T08-022c: a level this game does not have (a mod that is gone) must not end the game being played for a
        // picker that says nothing.
        if !self.levels.entries().iter().any(|entry| entry.id == id) {
            return Err(format!(
                "this save is of the level \"{id}\", which this game does not have"
            ));
        }
        // T13-001b: a game played with other mods than this run's is not mixed up silently.
        let now = self.mod_ids();
        // Read the install again only when the two differ.
        let stamped = if save.info.mods == now {
            now.clone()
        } else {
            self.saved_mods_that_count(&save.info.mods)
        };
        // Said once the save is known to load (T09-921).
        let tell_of_mods = || {
            if let Some(text) = other_mods_text(&stamped, &now) {
                crate::save_writer::report(&path, text);
            }
        };
        let custom_run = save.info.custom.unwrap_or(
            self.custom_run && !of_campaign && matches!(self.phase, Some(Phase::Playing(_))),
        );
        // T09-583: the game's own difficulty, not the settings'. T09-920: also for a game in progress, whose level is built first and
        // is what a death goes back to: its enemies had the health of the settings' difficulty then.
        let difficulty = save.info.difficulty;
        if let Some(carry) = save.info.carry.clone() {
            // T09-578: a level still to be started.
            self.custom_run = custom_run;
            self.pending_carry = Some(carry);
            self.pending_team = save.info.team;
            if let Some(difficulty) = difficulty {
                self.game.gameplay.difficulty = difficulty;
            }
            self.start_loading(&id);
            // T09-926: a level he has not seen yet: its films play, as they would have after the statistics.
            self.entry_movies = !self.custom_run && self.coop.is_none();
            tell_of_mods();
            if from_backup {
                tell_of_backup(&path);
            }
            return Ok(());
        }
        let state = save.read_state().map_err(|e| e.to_string())?;
        self.custom_run = custom_run;
        self.pending_carry = None;
        if let Some(difficulty) = difficulty {
            self.game.gameplay.difficulty = difficulty;
        }
        self.start_loading(&id);
        // It is read: the level loads with that much less in memory.
        save.state = Vec::new();
        // After `start_loading`, which forgets a load that was given up.
        self.pending_load = Some((save, state));
        tell_of_mods();
        if from_backup {
            tell_of_backup(&path);
        }
        Ok(())
    }

    /// The file F9 reads. A host's is the one of their co-op games, or the shared one while there is none (where builds before
    /// T09-952 wrote it, and a game begun alone can be gone on with as a team).
    pub(super) fn quick_loaded(&self) -> Option<PathBuf> {
        crate::save_writer::flush();
        self.save_path(self.quick_file())
            .filter(|path| path.is_file())
            .or_else(|| self.save_path(QUICK_SAVE))
    }

    /// F9 and "Load Game": the quick save.
    pub(super) fn quick_load(&mut self) {
        let path = self.quick_loaded();
        if let Err(e) = self.load_save(path) {
            self.note(&format!("Cannot load: {e}"));
            if self.is_playing() {
                self.capture_cursor(true);
            }
        }
    }

    /// "Continue" on the main menu: the newest save that loads. One that cannot be read is passed over for the one before it
    /// (T09-912). The player is told when none can be, and when a whole save was passed over (of a level a mod had, of a newer
    /// version): it is kept from the next automatic save (T09-926).
    pub(super) fn continue_game(&mut self) {
        let mut first_error = None;
        let mut passed_over: Vec<(PathBuf, String)> = Vec::new();
        // Also those that cannot be read: the reason the newest gives is what the player is told if none loads.
        for path in offered_saves(self.save_dir.clone().unwrap_or_default(), false) {
            match self.load_save(Some(path.clone())) {
                Ok(()) => {
                    for (skipped, e) in passed_over {
                        self.keep_passed_over(&skipped, &e);
                    }
                    return;
                }
                Err(e) => {
                    tracing::warn!(path = %path.display(), "cannot continue from it: {e}");
                    if SaveInfo::read(&path).is_ok() {
                        passed_over.push((path, e.clone()));
                    }
                    first_error.get_or_insert(e);
                }
            }
        }
        let e = first_error.unwrap_or_else(|| "there is no saved game".to_string());
        tracing::warn!("cannot continue: {e}");
        self.state.scene = Scene::Menu;
        self.menu.open_main();
        // The other saves, with the reason over them.
        self.open_slots(SlotMode::Load);
        if let Some(screen) = &mut self.slots {
            screen.set_message(&format!("Cannot continue: {e}"));
        }
    }

    /// "Continue" loaded an older save than the one at `path`, which `why` could not be loaded: say so once the game plays, and
    /// where it is an automatic one, which the next would replace, make it a save of the list (T09-926).
    fn keep_passed_over(&self, path: &Path, why: &str) {
        crate::save_writer::report(path, format!("A newer save was not loaded: {why}"));
        let automatic = [AUTO_SAVE, LEFT_OFF_SAVE, CUSTOM_LEFT_OFF_SAVE];
        let Some(dir) = path.parent().filter(|_| {
            path.file_name()
                .is_some_and(|name| automatic.iter().any(|a| name == *a))
        }) else {
            return;
        };
        let names: Vec<String> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .collect();
        let slot = dir.join(super::slots_screen::next_slot_file(
            names.iter().map(String::as_str),
        ));
        // Its time stays, so that it is the newest again when it can be loaded.
        if let Err(e) = std::fs::rename(path, &slot) {
            tracing::warn!(path = %path.display(), "cannot keep the save: {e}");
        }
    }
}

#[cfg(test)]
mod mod_stamp_tests {
    use super::other_mods_text;

    fn list(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn a_save_loaded_with_other_mods_says_so_and_with_the_same_ones_says_nothing() {
        assert_eq!(other_mods_text(&[], &[]), None);
        assert_eq!(other_mods_text(&list(&["a"]), &list(&["a"])), None);
        let text = other_mods_text(&list(&["sam2renovation"]), &[]).unwrap();
        assert!(
            text.contains("saved with sam2renovation") && text.contains("loaded with no mods"),
            "{text}"
        );
        let text = other_mods_text(&[], &list(&["a", "b"])).unwrap();
        assert!(
            text.contains("saved with no mods") && text.contains("a, b"),
            "{text}"
        );
        assert!(other_mods_text(&list(&["a", "b"]), &list(&["b", "a"])).is_some());
    }
}
