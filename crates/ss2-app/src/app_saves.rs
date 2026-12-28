//! Saving in the single-player campaign (T10-045): the quick save and load of the original's keys
//! (F6, F9) and of the pause menu, the autosave as a level starts, and "Continue" on the main menu.
//!
//! A load goes the way a level start does and then lays the saved game over the fresh level
//! ([`PlaySession::load_state`]). The saves are files of our own in the platform's save folder.

use std::path::{Path, PathBuf};

use crate::level_records::LevelRecords;
use ss2_game::campaign::PlayerCarry;
use ss2_game::play::{PlaySession, ReadState};
use ss2_game::rules::GameMode as _;
use ss2_game::save_game::{SaveDraft, SaveGame, SaveInfo, SaveProgress, SaveTotals};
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
/// The file written as the app goes to the background (T03-127).
pub(crate) const LEFT_OFF_SAVE: &str = "left_off.ss2save";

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

/// The save at `path` was damaged and the one before it is being loaded: said when its level is played.
fn tell_of_backup(path: &Path) {
    crate::save_writer::report(
        path,
        "The saved game is damaged. The one before it was loaded.".to_string(),
    );
}

impl App {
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

    /// The saves nobody asked for: the campaign's end removes them (T09-269).
    pub(super) fn automatic_saves(&self) -> impl Iterator<Item = PathBuf> {
        [AUTO_SAVE, LEFT_OFF_SAVE]
            .into_iter()
            .filter_map(|file| self.save_path(file))
    }

    /// Offer "Continue" on the main menu if there is a save.
    pub(super) fn refresh_continue(&mut self) {
        let can = self.newest_save().is_some();
        self.menu.set_can_continue(can);
    }

    /// A short line on the HUD, and in the log.
    pub(super) fn note(&mut self, text: &str) {
        tracing::info!("{text}");
        let said = ss2_ui::own_text::say(self.hud.strings(), text).into_owned();
        self.hud.say(Talker::Netricsa, &said, NOTE_SECONDS);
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
        if self.level_end.is_some() || !matches!(self.phase, Some(Phase::Playing(_))) {
            return;
        }
        // T03-098: packed and written by the save thread, as the automatic one is: on the frame a save of a few
        // megabytes held it for tens of milliseconds.
        match self.write_save_with(QUICK_SAVE, "", true) {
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
        match self.write_save_with(LEFT_OFF_SAVE, "", true) {
            Ok(()) => {}
            Err(e) if e == NOT_NOW => {}
            Err(e) => self.save_problem(&format!("The game was not saved: {e}")),
        }
    }

    /// Tell the player on the HUD what went wrong with a save.
    pub(super) fn save_problem(&mut self, text: &str) {
        tracing::warn!("{text}");
        let said = ss2_ui::own_text::say(self.hud.strings(), text).into_owned();
        self.hud.say(Talker::Netricsa, &said, PROBLEM_SECONDS);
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
                mods: self.mod_ids(),
                // The level just left has its record, the one to come has nothing yet.
                totals: self.save_dir.as_deref().map(|dir| {
                    let none = SaveTotals::default();
                    LevelRecords::load(dir).totals(id, none, none)
                }),
                debris: Vec::new(),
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
        // T08-022c: a level this game does not have (a mod that is gone) must not end the game being played for a
        // picker that says nothing.
        if !self.levels.entries().iter().any(|entry| entry.id == id) {
            return Err(format!(
                "this save is of the level \"{id}\", which this game does not have"
            ));
        }
        // T13-001b: a game played with other mods than this run's is not mixed up silently.
        if let Some(text) = other_mods_text(&save.info.mods, &self.mod_ids()) {
            crate::save_writer::report(&path, text);
        }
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
        let state = save.read_state().map_err(|e| e.to_string())?;
        self.pending_carry = None;
        self.start_loading(&id);
        // It is read: the level loads with that much less in memory.
        save.state = Vec::new();
        // After `start_loading`, which forgets a load that was given up.
        self.pending_load = Some((save, state));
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
