//! Saving in the single-player campaign (T10-045): the quick save and load of the original's keys
//! (F6, F9) and of the pause menu, the autosave as a level starts, and "Continue" on the main menu.
//!
//! A load goes the way a level start does and then lays the saved game over the fresh level
//! ([`PlaySession::load_state`]). The saves are files of our own in the platform's save folder.

use std::path::{Path, PathBuf};

use ss2_game::campaign::PlayerCarry;
use ss2_game::play::PlaySession;
use ss2_game::rules::GameMode as _;
use ss2_game::save_game::{SaveGame, SaveInfo, SaveProgress};
use ss2_game::weapon_switch::PlayerWeapons;
use ss2_ui::hud::messages::Talker;
use ss2_ui::slot_screen::SlotMode;

use super::{App, Phase, Playing, Scene};

/// The file F6 writes and F9 reads.
pub(crate) const QUICK_SAVE: &str = "quicksave.ss2save";
/// The extension of every save's file.
pub(crate) const SAVE_EXTENSION: &str = "ss2save";
/// The file written as a level starts.
pub(crate) const AUTO_SAVE: &str = "autosave.ss2save";

/// Seconds a "Game saved" line stays.
const NOTE_SECONDS: f32 = 2.0;
/// Seconds a line about a save that went wrong stays.
const PROBLEM_SECONDS: f32 = 6.0;

/// Why there is no save at a moment that has none (see [`can_save`]).
const NOT_NOW: &str = "not now";

/// The game `playing` is at.
fn save_of(playing: &Playing, name: &str) -> Result<SaveGame, String> {
    let info = SaveInfo {
        level_id: playing.level_id.clone(),
        level_name: playing.name.clone(),
        name: name.to_string(),
        carry: None,
        team: playing.seat_weapons.team(),
        difficulty: Some(playing.session.game_mode().rules().difficulty()),
        progress: Some(SaveProgress::of(&playing.session)),
    };
    SaveGame::of(info, &playing.session, playing.weapons.as_ref()).map_err(|e| e.to_string())
}

/// Why a joined player cannot save or load (T08-022c).
const ONLY_THE_HOST: &str = "only the host can do that in a co-op game";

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
    session: &mut PlaySession,
    weapons: &mut Option<PlayerWeapons>,
    combo_weapons: bool,
) -> Result<(), String> {
    session.load_state(&save.state).map_err(|e| e.to_string())?;
    if weapons.is_some()
        && let Some(mut saved) = save.weapons
    {
        saved.set_combo_weapons(combo_weapons);
        *weapons = Some(saved);
    }
    Ok(())
}

/// The save at `path` was damaged and the one before it is being loaded: said when its level is played.
fn tell_of_backup(path: &Path) {
    crate::save_writer::report(
        path,
        "The saved game is damaged. The one before it was loaded.".to_string(),
    );
}

impl App {
    fn save_path(&self, name: &str) -> Option<PathBuf> {
        self.save_dir.as_ref().map(|dir| dir.join(name))
    }

    /// The save written last (quick, automatic or a slot), what "Continue" loads.
    fn newest_save(&self) -> Option<PathBuf> {
        crate::save_writer::flush();
        let dir = self.save_dir.as_ref()?;
        std::fs::read_dir(dir)
            .ok()?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|path| path.extension().is_some_and(|x| x == SAVE_EXTENSION))
            .filter_map(|path| {
                let written = std::fs::metadata(&path).ok()?.modified().ok()?;
                Some((written, path))
            })
            .max_by_key(|(written, _)| *written)
            .map(|(_, path)| path)
    }

    /// The automatic save's file (T09-269: the campaign's end removes it).
    pub(super) fn save_path_of_auto(&self) -> Option<PathBuf> {
        self.save_path(AUTO_SAVE)
    }

    /// Offer "Continue" on the main menu if there is a save.
    pub(super) fn refresh_continue(&mut self) {
        let can = self.newest_save().is_some();
        self.menu.set_can_continue(can);
    }

    /// A short line on the HUD, and in the log.
    pub(super) fn note(&mut self, text: &str) {
        tracing::info!("{text}");
        self.hud.say(Talker::Netricsa, text, NOTE_SECONDS);
    }

    /// Write the game into the file `file` of the save folder, listed under `name` (empty: by its file name).
    pub(super) fn write_save(&mut self, file: &str, name: &str) -> Result<(), String> {
        self.write_save_with(file, name, false)
    }

    /// [`Self::write_save`]; with `later` the packing and the file are left to a thread (`save_writer`), and whatever
    /// reads the folder waits for it.
    fn write_save_with(&mut self, file: &str, name: &str, later: bool) -> Result<(), String> {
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
        let save = save_of(playing, name)?;
        let bytes = save.state.len();
        if later {
            crate::save_writer::write_later(save, path.clone());
        } else {
            save.write(&path).map_err(|e| e.to_string())?;
        }
        tracing::info!(path = %path.display(), bytes, later, "game saved");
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
        if self.level_end.is_some() || !matches!(self.phase, Some(Phase::Playing(_))) {
            return;
        }
        match self.write_save(QUICK_SAVE, "") {
            Ok(()) => {}
            Err(e) => self.note(&format!("Cannot save: {e}")),
        }
    }

    /// As a level starts.
    pub(super) fn autosave(&mut self) {
        // T10-077: a client's own campaign is not where the host's game is.
        if self.save_dir.is_some()
            && !self.is_coop_client()
            && let Err(e) = self.write_save_with(AUTO_SAVE, "", true)
        {
            tracing::warn!("no autosave: {e}");
            if e != NOT_NOW {
                self.save_problem(&format!("The game was not saved: {e}"));
            }
        }
    }

    /// Tell the player on the HUD what went wrong with a save.
    fn save_problem(&mut self, text: &str) {
        tracing::warn!("{text}");
        self.hud.say(Talker::Netricsa, text, PROBLEM_SECONDS);
    }

    /// Tell the player what the save writer reported, once a level is being played.
    pub(super) fn tell_save_problems(&mut self) {
        if !self.is_playing() {
            return;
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
        let Some(path) = self.save_path(AUTO_SAVE) else {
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
        let (save, from_backup) = SaveGame::read_or_backup(&path).map_err(|e| e.to_string())?;
        let id = save.info.level_id.clone();
        if let Some(carry) = save.info.carry.clone() {
            // T09-578: a level still to be started.
            self.pending_carry = Some(carry);
            self.pending_team = save.info.team;
            // T09-583: the campaign's own difficulty, not the settings'.
            if let Some(difficulty) = save.info.difficulty {
                self.game.gameplay.difficulty = difficulty;
            }
            self.start_loading(&id);
            if from_backup {
                tell_of_backup(&path);
            }
            return Ok(());
        }
        PlaySession::check_state(&save.state).map_err(|e| e.to_string())?;
        self.pending_carry = None;
        self.start_loading(&id);
        // After `start_loading`, which forgets a load that was given up.
        self.pending_load = Some(save);
        if from_backup {
            tell_of_backup(&path);
        }
        Ok(())
    }

    /// F9 and "Load Game": the quick save.
    pub(super) fn quick_load(&mut self) {
        let path = self.save_path(QUICK_SAVE);
        if let Err(e) = self.load_save(path) {
            self.note(&format!("Cannot load: {e}"));
            if self.is_playing() {
                self.capture_cursor(true);
            }
        }
    }

    /// "Continue" on the main menu.
    pub(super) fn continue_game(&mut self) {
        let path = self.newest_save();
        if let Err(e) = self.load_save(path) {
            tracing::warn!("cannot continue: {e}");
            self.state.scene = Scene::Menu;
            self.menu.open_main();
            // The other saves, with the reason over them.
            self.open_slots(SlotMode::Load);
            if let Some(screen) = &mut self.slots {
                screen.set_message(&format!("Cannot continue: {e}"));
            }
        }
    }
}
