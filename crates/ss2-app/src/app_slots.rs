//! The save and load lists (T10-033): "Save Game" and "Load Game" of the pause, game-over and single player
//! menus open them over the menu; the files are those of [`super::saves`] in the save folder.
//!
//! The screen is `ss2_ui::slot_screen`; this is the part that reads the folder, writes and loads the choice,
//! and keeps the picture of the focused save's level on the GPU.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ss2_game::save_game::{SaveGameError, SaveInfo, SaveTotals};
use ss2_platform_api::{InputEvent, KeyCode};
use ss2_ui::slot_screen::{SlotCommand, SlotEntry, SlotMode, SlotScreen};
use ss2_ui::{DrawList, UiInput};

use super::movies::{MovieAfter, extras};
use super::saves::SAVE_EXTENSION;
use super::{App, Phase, Scene};
use crate::loading_screen::level_picture;

/// What stands for the level of a save that cannot be read.
const DAMAGED: &str = "Damaged save";
/// What stands for the level of a save whose header another version of the game wrote (T08-022c).
const OTHER_VERSION: &str = "Save of another version";

/// The name a save is listed by: the one the player typed, else what its file is called ("QUICK SAVE",
/// "AUTOSAVE", "SAVE 0003").
fn slot_name(file: &str, given: &str) -> String {
    let given = given.trim();
    if !given.is_empty() {
        return given.to_string();
    }
    let stem = Path::new(file)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(file);
    match stem {
        "quicksave" => "QUICK SAVE".to_string(),
        "coop_quicksave" => "CO-OP QUICK SAVE".to_string(),
        "autosave" => "AUTOSAVE".to_string(),
        "left_off" => "WHERE YOU LEFT OFF".to_string(),
        "coop_autosave" => "CO-OP AUTOSAVE".to_string(),
        "coop_left_off" => "CO-OP: WHERE YOU LEFT OFF".to_string(),
        "custom_left_off" => "CUSTOM LEVEL: WHERE YOU LEFT OFF".to_string(),
        other => other.replace('_', " ").to_uppercase(),
    }
}

/// The number `save_<number>` names, if it does.
fn slot_number(file: &str) -> Option<u32> {
    Path::new(file)
        .file_stem()?
        .to_str()?
        .strip_prefix("save_")?
        .parse()
        .ok()
}

/// "just now", "5 min ago", "3 h ago", "2 days ago".
pub(super) fn age(elapsed: Duration) -> String {
    let secs = elapsed.as_secs();
    match secs {
        0..60 => "just now".to_string(),
        60..3600 => format!("{} min ago", secs / 60),
        3600..86_400 => format!("{} h ago", secs / 3600),
        86_400..172_800 => "1 day ago".to_string(),
        _ => format!("{} days ago", secs / 86_400),
    }
}

/// "2026-12-15 15:03" in the player's time zone, `offset` seconds from UTC on that date
/// (`ss2_platform::local_time`); where the platform does not say, "2026-12-15 14:03 UTC".
pub(crate) fn date(written: SystemTime, offset: Option<i32>) -> String {
    let secs = written
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()) as i64
        + i64::from(offset.unwrap_or(0));
    let (days, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Days since 1970-01-01 to a civil date (proleptic Gregorian).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let zone = if offset.is_some() { "" } else { " UTC" };
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}{zone}",
        rest / 3600,
        rest % 3600 / 60
    )
}

/// What the list says of how far a save is, a line each (T10-053): the difficulty and the time played, then the score,
/// the kills and the secrets. A save that does not know one of them leaves it out.
fn details(info: &SaveInfo) -> Vec<String> {
    let mut first = Vec::new();
    // T13-001b: a game played with mods says so, so that it is not taken for one without.
    let mods = info.mods.join(", ");
    if let Some(difficulty) = info.difficulty {
        first.push(crate::level_end::difficulty_name(difficulty).to_string());
    }
    let mut lines = Vec::new();
    // T10-155: the time and the score over all levels; a save of an older build has its own.
    let own = info.progress.map(|p| SaveTotals {
        seconds: p.seconds,
        score: p.score,
    });
    if let Some(all) = info.totals.or(own) {
        let (h, m, s) = (all.seconds / 3600, all.seconds / 60 % 60, all.seconds % 60);
        first.push(format!("played {h}:{m:02}:{s:02}"));
        lines.push(format!("score {}", all.score));
    }
    if let Some(p) = &info.progress {
        lines.push(format!(
            "kills {}/{}   secrets {}/{}",
            p.kills[0], p.kills[1], p.secrets[0], p.secrets[1]
        ));
    }
    if !first.is_empty() {
        lines.insert(0, first.join("   "));
    }
    if !mods.is_empty() {
        lines.push(format!("mods: {mods}"));
    }
    // T08-022c: a save this build refuses (the player sees why before choosing it).
    if let Err(refused) = info.check_format() {
        lines.insert(0, refused.to_string());
    }
    lines
}

/// The names of the save files in `dir`, whether they can be read or not.
fn save_files(dir: &Path) -> Vec<String> {
    crate::save_writer::flush();
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    read.filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x == SAVE_EXTENSION))
        .filter_map(|e| e.file_name().into_string().ok())
        .collect()
}

/// The saves in `dir`, newest first, with what each file says of itself. A file that does not say it is
/// listed by its backup (which a load of it takes), or as damaged.
pub(super) fn list_saves(dir: &Path, now: SystemTime) -> Vec<(SlotEntry, SystemTime)> {
    let mut saves: Vec<(SlotEntry, SystemTime)> = save_files(dir)
        .into_iter()
        .filter_map(|file| {
            let path = dir.join(&file);
            let written = std::fs::metadata(&path).ok()?.modified().ok()?;
            let info = SaveInfo::read_or_backup(&path).unwrap_or_else(|e| {
                tracing::warn!("cannot read the save {file}: {e}");
                let other = !matches!(
                    e,
                    SaveGameError::NotASave | SaveGameError::Damaged | SaveGameError::Io(_)
                );
                SaveInfo {
                    level_name: if other { OTHER_VERSION } else { DAMAGED }.to_string(),
                    ..SaveInfo::default()
                }
            });
            let name = slot_name(&file, &info.name);
            let mut entry = SlotEntry::new(&file, &name, &info.level_id, &info.level_name);
            let offset = ss2_platform::local_time::utc_offset_seconds(written);
            entry.date = date(written, offset);
            entry.age = age(now.duration_since(written).unwrap_or_default());
            entry.details = details(&info);
            Some((entry, written))
        })
        .collect();
    saves.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.file.cmp(&b.0.file)));
    saves
}

/// The file name of a new slot: one number past the highest `save_<number>` there is.
pub(super) fn next_slot_file<'a>(files: impl Iterator<Item = &'a str>) -> String {
    let next = files.filter_map(slot_number).max().map_or(1, |n| n + 1);
    format!("save_{next:04}.{SAVE_EXTENSION}")
}

impl App {
    /// Show the save or load list over the menu.
    pub(super) fn open_slots(&mut self, mode: SlotMode) {
        let entries: Vec<SlotEntry> = self
            .save_dir
            .as_deref()
            .map(|dir| list_saves(dir, SystemTime::now()))
            .unwrap_or_default()
            .into_iter()
            .map(|(mut entry, _)| {
                // The save keeps the name it was made with; the list shows the language in force.
                if let Some(name) = self.levels.shown_name_if_known(&entry.level_id) {
                    entry.level = name;
                }
                entry
            })
            .collect();
        let mut screen = SlotScreen::new(mode, entries);
        if let Some(Phase::Playing(playing)) = &self.phase {
            screen.set_default_name(&self.levels.shown_name(&playing.level_id));
        }
        if self.is_coop_client() && matches!(mode, SlotMode::Save | SlotMode::Load) {
            // T10-211: said before a name is typed or a save is chosen, not after it.
            let what = if mode == SlotMode::Save {
                "save"
            } else {
                "load"
            };
            screen.set_message(&format!("Cannot {what}: {}", super::saves::ONLY_THE_HOST));
        } else if mode == SlotMode::Save && !self.can_save_now() {
            screen.set_message("The game cannot be saved now.");
        }
        self.slots = Some(screen);
    }

    /// "Extras": the list of the game's movies, over the menu (T10-091).
    pub(super) fn open_extras(&mut self) {
        let entries = extras::movie_list(&self.levels);
        self.slots = Some(SlotScreen::new(SlotMode::Movies, entries));
    }

    /// Whether a game is being played that a save can be made of (the pause menu is over it).
    fn can_save_now(&self) -> bool {
        matches!(self.phase, Some(Phase::Playing(_))) && self.level_end.is_none()
    }

    /// Close the list and let go of the picture.
    pub(super) fn close_slots(&mut self) {
        self.slots = None;
        if self.slots_picture.take().is_some()
            && let Some(renderer) = self.renderer.as_mut()
        {
            self.menu_view.set_level_picture(renderer, None);
        }
    }

    /// An input while the list is up.
    pub(super) fn slots_input(&mut self, input: UiInput) {
        let Some(command) = self.slots.as_mut().and_then(|s| s.handle(input)) else {
            return;
        };
        self.slots_command(command);
    }

    /// What the list asked for.
    fn slots_command(&mut self, command: SlotCommand) {
        match command {
            SlotCommand::Back
                if self
                    .slots
                    .as_ref()
                    .is_some_and(|s| s.mode() == SlotMode::Mods) =>
            {
                self.leave_mods();
            }
            SlotCommand::Back => self.close_slots(),
            SlotCommand::Move(id, later) => self.move_mod(&id, later),
            SlotCommand::Load(id)
                if self
                    .slots
                    .as_ref()
                    .is_some_and(|s| s.mode() == SlotMode::Mods) =>
            {
                self.toggle_mod(&id);
            }
            SlotCommand::Load(entry)
                if self
                    .slots
                    .as_ref()
                    .is_some_and(|s| s.mode() == SlotMode::Movies)
                    && extras::episode_of_entry(&entry).is_some() =>
            {
                let folder = extras::episode_of_entry(&entry).unwrap_or_default();
                let entries = extras::episode_movies(&self.levels, folder);
                if let Some(screen) = &mut self.slots {
                    screen.open_sub(entries);
                }
            }
            SlotCommand::Load(movie)
                if self
                    .slots
                    .as_ref()
                    .is_some_and(|s| s.mode() == SlotMode::Movies) =>
            {
                self.begin_movies(vec![movie], MovieAfter::Nothing);
            }
            SlotCommand::Load(file)
                if self
                    .slots
                    .as_ref()
                    .is_some_and(|s| s.mode() == SlotMode::Demos) =>
            {
                self.play_demo(&file);
            }
            SlotCommand::Load(player)
                if self
                    .slots
                    .as_ref()
                    .is_some_and(|s| s.mode() == SlotMode::Players) =>
            {
                self.throw_out(&player);
            }
            SlotCommand::Load(level)
                if self
                    .slots
                    .as_ref()
                    .is_some_and(|s| s.mode() == SlotMode::Levels) =>
            {
                self.vote_for_level(&level);
            }
            SlotCommand::Load(file) => {
                let path = self.save_dir.as_ref().map(|dir| dir.join(&file));
                if let Err(e) = self.load_save(path) {
                    tracing::warn!("cannot load {file}: {e}");
                    if let Some(screen) = &mut self.slots {
                        screen.set_message(&format!("Cannot load: {e}"));
                    }
                }
            }
            SlotCommand::SaveNew(name) => {
                // Damaged files count: a new save must not land on one that may have a backup.
                let existing = self.save_dir.as_deref().map(save_files).unwrap_or_default();
                let file = next_slot_file(existing.iter().map(String::as_str));
                self.save_into_slot(&file, &name);
            }
            SlotCommand::Overwrite(file, name) => self.save_into_slot(&file, &name),
        }
    }

    /// Keys and typed text while the "Enter name" popup is up: they type, they do not navigate. F12 still
    /// takes a screenshot.
    pub(super) fn naming_input(&mut self, input: &InputEvent) {
        if let InputEvent::Key {
            key: KeyCode::F12,
            pressed: true,
            repeat,
        } = input
        {
            self.key_pressed(KeyCode::F12, *repeat);
            return;
        }
        let Some(input) = self.wizard_keys.map(input, true) else {
            return;
        };
        let Some(command) = self
            .slots
            .as_mut()
            .and_then(|slots| slots.handle_typing(input))
        else {
            return;
        };
        self.slots_command(command);
    }

    /// Write the game into `file`, listed under `name`, and go back to playing.
    fn save_into_slot(&mut self, file: &str, name: &str) {
        match self.write_save(file, name) {
            Ok(()) => {
                self.close_slots();
                self.state.scene = Scene::Playing;
                if self.is_playing() {
                    self.capture_cursor(true);
                }
            }
            Err(e) => {
                tracing::warn!("cannot save {file}: {e}");
                if let Some(screen) = &mut self.slots {
                    screen.set_message(&format!("Cannot save: {e}"));
                }
            }
        }
    }

    /// The list on screen: the picture of the focused save's level is made ready first.
    pub(super) fn draw_slots(&mut self, list: &mut DrawList, time: f32) -> bool {
        self.refresh_players();
        let Some(screen) = &self.slots else {
            return false;
        };
        let wanted = screen
            .focused()
            .filter(|_| screen.mode() != SlotMode::Players)
            .map(|e| e.level_id.clone());
        if wanted != self.slots_picture
            && let Some(renderer) = self.renderer.as_mut()
        {
            let picture = wanted.as_deref().and_then(|id| match screen.mode() {
                SlotMode::Mods => self.mods_page.picture(renderer, &self.levels, id),
                _ => level_picture(renderer, &self.levels, id),
            });
            self.menu_view.set_level_picture(renderer, picture);
            self.slots_picture = wanted;
        }
        list.clear();
        screen.draw(list);
        self.menu_view.build_slots(&screen.view(), time)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_are_named_for_the_player() {
        assert_eq!(slot_name("quicksave.ss2save", ""), "QUICK SAVE");
        let quick = slot_name(crate::app::saves::COOP_QUICK_SAVE, "");
        assert_eq!(quick, "CO-OP QUICK SAVE");
        assert_eq!(slot_name("autosave.ss2save", ""), "AUTOSAVE");
        let left_off = slot_name(crate::app::saves::LEFT_OFF_SAVE, "");
        assert_eq!(left_off, "WHERE YOU LEFT OFF");
        assert_eq!(
            slot_name(crate::app::saves::COOP_AUTO_SAVE, ""),
            "CO-OP AUTOSAVE"
        );
        assert_eq!(
            slot_name(crate::app::saves::COOP_LEFT_OFF_SAVE, ""),
            "CO-OP: WHERE YOU LEFT OFF"
        );
        assert_eq!(
            slot_name(crate::app::saves::CUSTOM_LEFT_OFF_SAVE, ""),
            "CUSTOM LEVEL: WHERE YOU LEFT OFF"
        );
        assert_eq!(slot_name("save_0012.ss2save", ""), "SAVE 0012");
    }

    #[test]
    fn a_name_the_player_gave_is_what_the_list_shows() {
        assert_eq!(
            slot_name("save_0012.ss2save", "Before the boss"),
            "Before the boss"
        );
        assert_eq!(slot_name("save_0012.ss2save", "   "), "SAVE 0012");
    }

    #[test]
    fn a_new_slot_is_one_past_the_highest() {
        let none: [&str; 0] = [];
        assert_eq!(next_slot_file(none.into_iter()), "save_0001.ss2save");
        let files = [
            "quicksave.ss2save",
            "save_0003.ss2save",
            "save_0010.ss2save",
            "save_x.ss2save",
        ];
        assert_eq!(next_slot_file(files.into_iter()), "save_0011.ss2save");
    }

    #[test]
    fn dates_and_ages_read_well() {
        let at = |secs| UNIX_EPOCH + Duration::from_secs(secs);
        let date_utc = |time| date(time, None);
        assert_eq!(date_utc(at(0)), "1970-01-01 00:00 UTC");
        // 2026-12-15 14:03:20 UTC.
        assert_eq!(date_utc(at(1_797_343_400)), "2026-12-15 14:03 UTC");
        // A leap day.
        assert_eq!(date_utc(at(1_709_208_000)), "2024-02-29 12:00 UTC");
        // In the player's zone: summer and winter offsets, across midnight and the year, half an hour.
        assert_eq!(date(at(1_797_343_400), Some(3600)), "2026-12-15 15:03");
        assert_eq!(date(at(1_797_343_400), Some(7200)), "2026-12-15 16:03");
        assert_eq!(date(at(0), Some(-3600)), "1969-12-31 23:00");
        assert_eq!(date(at(1_798_761_000), Some(19_800)), "2027-01-01 05:20");
        assert_eq!(age(Duration::from_secs(5)), "just now");
        assert_eq!(age(Duration::from_secs(300)), "5 min ago");
        assert_eq!(age(Duration::from_secs(7300)), "2 h ago");
        assert_eq!(age(Duration::from_secs(90_000)), "1 day ago");
        assert_eq!(age(Duration::from_secs(200_000)), "2 days ago");
    }

    #[test]
    fn a_save_says_how_far_it_is_and_an_old_one_says_nothing() {
        let mut info = SaveInfo::default();
        assert!(details(&info).is_empty());
        info.difficulty = Some(ss2_game::difficulty::Difficulty::Hard);
        info.progress = Some(ss2_game::save_game::SaveProgress {
            score: 1200,
            kills: [3, 40],
            secrets: [1, 5],
            seconds: 3675,
        });
        assert_eq!(
            details(&info),
            [
                "HARD   played 1:01:15",
                "score 1200",
                "kills 3/40   secrets 1/5"
            ]
        );
        // T10-155: with the totals over all levels, those are told.
        info.totals = Some(SaveTotals {
            seconds: 7200,
            score: 5000,
        });
        assert_eq!(details(&info)[..2], ["HARD   played 2:00:00", "score 5000"]);
    }

    #[test]
    fn a_save_made_with_mods_names_them() {
        let info = SaveInfo {
            mods: vec!["sam2renovation".to_string(), "other".to_string()],
            ..SaveInfo::default()
        };
        assert_eq!(details(&info), ["mods: sam2renovation, other"]);
    }

    #[test]
    fn the_list_has_the_saves_newest_first_and_names_the_damaged_ones() {
        let folder = std::env::temp_dir().join(format!("ss2rs-slots-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("folder");
        let info = ss2_game::save_game::SaveInfo {
            carry: None,
            team: Vec::new(),
            difficulty: None,
            level_id: "1_1_jungle".to_string(),
            level_name: "Jungle".to_string(),
            name: String::new(),
            progress: None,
            mods: Vec::new(),
            totals: None,
            debris: Vec::new(),
            ..Default::default()
        };
        let save = ss2_game::save_game::SaveGame {
            info,
            weapons: None,
            state: vec![1, 2, 3],
        };
        let named = ss2_game::save_game::SaveGame {
            info: ss2_game::save_game::SaveInfo {
                carry: None,
                name: "Before the boss".to_string(),
                ..save.info.clone()
            },
            ..save.clone()
        };
        named
            .write(&folder.join("save_0001.ss2save"))
            .expect("writes");
        std::thread::sleep(Duration::from_millis(30));
        save.write(&folder.join("quicksave.ss2save"))
            .expect("writes");
        std::fs::write(folder.join("notes.txt"), b"x").expect("writes");
        std::thread::sleep(Duration::from_millis(30));
        std::fs::write(folder.join("save_0007.ss2save"), b"junk").expect("writes");
        // Written twice, then damaged: its backup says what it is.
        let twice = folder.join("save_0008.ss2save");
        named.write(&twice).expect("writes");
        named.write(&twice).expect("writes");
        std::thread::sleep(Duration::from_millis(30));
        std::fs::write(&twice, b"junk").expect("writes");
        let files = save_files(&folder);
        assert_eq!(
            next_slot_file(files.iter().map(String::as_str)),
            "save_0009.ss2save",
            "a damaged file keeps its number"
        );
        let listed = list_saves(&folder, SystemTime::now());
        std::fs::remove_dir_all(&folder).expect("cleans up");
        let files: Vec<&str> = listed.iter().map(|(e, _)| e.file.as_str()).collect();
        assert_eq!(
            files,
            [
                "save_0008.ss2save",
                "save_0007.ss2save",
                "quicksave.ss2save",
                "save_0001.ss2save"
            ]
        );
        assert_eq!(listed[0].0.name, "Before the boss");
        assert_eq!(listed[1].0.name, "SAVE 0007");
        assert_eq!(listed[1].0.level, DAMAGED);
        // The quick save has no name of its own, the numbered one carries the typed name.
        assert_eq!(listed[2].0.name, "QUICK SAVE");
        assert_eq!(listed[3].0.name, "Before the boss");
        assert_eq!(listed[2].0.level, "Jungle");
        assert_eq!(listed[2].0.level_id, "1_1_jungle");
    }
}
