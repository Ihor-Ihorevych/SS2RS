//! The single player set-up screen (T10-164, `ss2_ui::single_setup`): it opens over the level list for the level
//! chosen there, and over the difficulty screen by F1.
//!
//! As in the original, the seven boxes are the player's own settings: every way out of the screen keeps them, and the
//! game that starts is made with them.

use ss2_game::difficulty::Difficulty;
use ss2_ui::MenuCommand;
use ss2_ui::UiInput;
use ss2_ui::level_select::LevelPicker;
use ss2_ui::single_setup::{SetupCommand, SetupOptions, SetupScreen};

use super::{App, Phase};

/// The screen and the level it was opened for.
pub(super) struct Setup {
    pub(super) screen: SetupScreen,
    /// `None`: opened by F1 on the difficulty screen; "start game" then begins the campaign.
    level: Option<String>,
}

impl App {
    /// The level list of "Custom Level", in the original's order.
    pub(super) fn new_picker(&self) -> LevelPicker {
        let mut picker = LevelPicker::new(self.levels.custom_entries());
        picker.select(&self.game.last_level);
        picker
    }

    /// Show the set-up screen for `level`.
    pub(super) fn open_setup(&mut self, level: Option<String>) {
        let rules = &self.game.rules;
        let options = SetupOptions {
            difficulty: Difficulty::ALL
                .iter()
                .position(|d| *d == self.game.gameplay.difficulty)
                .unwrap_or(2) as u8,
            enemy_multiplier: rules.enemy_multiplier,
            enemy_max_multiplier: rules.enemy_max_multiplier,
            rocket_jumping: rules.rocket_jumping,
            combo_weapons: self.state.settings.combo_weapons,
            sprinting: self.game.gameplay.sprinting,
            use_lives: rules.use_lives,
        };
        let name = level
            .as_deref()
            .map_or_else(|| "NEW GAME".to_string(), |id| self.levels.shown_name(id));
        self.setup = Some(Setup {
            screen: SetupScreen::new(options, &name),
            level,
        });
    }

    /// An input while the screen is up.
    pub(super) fn setup_input(&mut self, input: UiInput) {
        let Some(setup) = &mut self.setup else {
            return;
        };
        let Some(command) = setup.screen.handle(input) else {
            return;
        };
        let (o, level) = (setup.screen.options(), setup.level.take());
        self.setup = None;
        if let Some(chosen) = Difficulty::ALL.get(usize::from(o.difficulty)) {
            self.game.gameplay.difficulty = *chosen;
        }
        self.game.rules.enemy_multiplier = o.enemy_multiplier;
        self.game.rules.enemy_max_multiplier = o.enemy_max_multiplier;
        self.game.rules.rocket_jumping = o.rocket_jumping;
        self.game.rules.use_lives = o.use_lives;
        self.game.gameplay.combo_weapons = o.combo_weapons;
        self.game.gameplay.sprinting = o.sprinting;
        self.keep_gameplay_options();
        match command {
            SetupCommand::Start => match level {
                Some(id) => {
                    // T09-579: a level picked on its own starts from its chapter alone.
                    self.pending_carry = None;
                    self.pending_team.clear();
                    self.start_loading(&id);
                    // T09-912: it is not the campaign: no automatic save over the campaign's.
                    self.custom_run = true;
                }
                // T09-912: a new game over the campaign's automatic save asks first, as the difficulty screen's rows do.
                None if self.menu.replaces_autosave() => {
                    self.menu.ask_new_game(o.difficulty);
                }
                None => {
                    self.run_menu_commands(vec![MenuCommand::StartGame]);
                    self.start_campaign();
                }
            },
            SetupCommand::SelectLevel => {
                if !matches!(self.phase, Some(Phase::Picking(_))) {
                    self.run_menu_commands(vec![MenuCommand::StartGame]);
                }
                if let (Some(id), Some(Phase::Picking(picker))) = (level, &mut self.phase) {
                    picker.select(&id);
                }
            }
            // The list or the difficulty screen is still underneath.
            SetupCommand::Back => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ss2_core::input::NavInput;
    use ss2_platform_api::KeyCode;
    use ss2_ui::ScreenId;
    use ss2_ui::level_select::PickerEntry;
    use ss2_vfs::MemoryVfs;

    use super::super::tests::app;
    use super::*;
    use crate::level_session::GameData;
    use crate::play::Levels;

    fn nav(a: &mut App, n: NavInput) {
        a.dispatch(UiInput::Nav(n));
    }

    #[test]
    fn a_level_of_the_list_opens_the_set_up_which_keeps_its_boxes_and_starts() {
        let mut a = app();
        a.run_menu_commands(vec![MenuCommand::StartGame]);
        nav(&mut a, NavInput::Activate);
        assert!(a.setup.is_some(), "not loaded at once");
        assert!(matches!(a.phase, Some(Phase::Picking(_))));
        // Back keeps the boxes too: one down to "select level", one more to the difficulty.
        nav(&mut a, NavInput::Down);
        nav(&mut a, NavInput::Down);
        nav(&mut a, NavInput::Right);
        nav(&mut a, NavInput::Back);
        assert!(a.setup.is_none());
        assert_eq!(a.game.gameplay.difficulty, Difficulty::ALL[3]);
        nav(&mut a, NavInput::Activate);
        // Up from "start game" to "use lives".
        nav(&mut a, NavInput::Up);
        nav(&mut a, NavInput::Activate);
        nav(&mut a, NavInput::Down);
        nav(&mut a, NavInput::Activate);
        assert!(matches!(a.phase, Some(Phase::Loading(_))));
        assert!(a.setup.is_none() && !a.game.rules.use_lives);
        assert!(
            a.custom_run,
            "T09-912: a level of its own, not the campaign"
        );
    }

    #[test]
    fn f1_on_the_difficulty_screen_opens_the_set_up_and_start_begins_a_new_game() {
        let mut a = app();
        a.menu.set_original(true);
        a.menu.open_single();
        nav(&mut a, NavInput::Activate);
        assert_eq!(a.menu.screen(), ScreenId::Difficulty);
        a.key_pressed(KeyCode::F1, false);
        assert!(a.setup.is_some());
        nav(&mut a, NavInput::Activate);
        assert!(matches!(a.phase, Some(Phase::Loading(_))));
        assert!(a.entry_movies, "a new game, with its movies");
        assert!(!a.custom_run);
    }

    /// T09-912: the set-up screen's start of a new game asks first when it would replace the campaign's automatic save.
    #[test]
    fn f1_start_asks_first_over_an_automatic_save() {
        let mut a = app();
        a.menu.set_original(true);
        a.menu.set_replaces_autosave(true);
        a.menu.open_single();
        nav(&mut a, NavInput::Activate);
        a.key_pressed(KeyCode::F1, false);
        nav(&mut a, NavInput::Activate);
        assert!(a.setup.is_none());
        assert!(a.phase.is_none(), "not started yet");
        assert!(a.menu.question().is_some());
        // "No" is where it opens.
        nav(&mut a, NavInput::Activate);
        assert!(a.phase.is_none() && a.menu.question().is_none());
        a.key_pressed(KeyCode::F1, false);
        nav(&mut a, NavInput::Activate);
        nav(&mut a, NavInput::Left);
        nav(&mut a, NavInput::Activate);
        assert!(matches!(a.phase, Some(Phase::Loading(_))));
    }

    #[test]
    fn the_list_opens_on_the_level_played_last() {
        let mut a = app();
        let mut vfs = MemoryVfs::new();
        for id in ["1_1_a", "1_2_b"] {
            let dir = format!("content/serioussam2/levels/01_x/{id}");
            vfs.insert(&format!("{dir}/{id}.wld"), Vec::new()).unwrap();
            vfs.insert(&format!("{dir}/{id}.nfo"), b"LEVEL\n".to_vec())
                .unwrap();
        }
        a.levels = Arc::new(Levels::new(Some(
            GameData::from_vfs(Arc::new(vfs)).unwrap(),
        )));
        assert_eq!(a.new_picker().focused(), Some("1_1_a"));
        a.keep_last_level("1_2_b");
        assert_eq!(a.new_picker().focused(), Some("1_2_b"));
    }

    #[test]
    fn a_level_entered_is_kept_as_the_last_one_unless_it_is_a_co_op_game() {
        let mut a = app();
        a.start_level = Some(crate::play::TEST_ROOM_ID.to_string());
        super::super::tests::until_playing(&mut a);
        assert_eq!(a.game.last_level, crate::play::TEST_ROOM_ID);
        a.game.last_level.clear();
        let args = crate::coop_runtime::CoopArgs {
            role: crate::coop_runtime::CoopRole::Client {
                addr: "127.0.0.1:9".into(),
            },
            name: "Ann".into(),
            dedicated: false,
            max_players: None,
            password: String::new(),
        };
        a.coop = Some(crate::coop_app::CoopApp::start(&args, "").unwrap());
        a.keep_last_level("1_2_b");
        assert_eq!(a.game.last_level, "");
    }

    /// A level for deathmatch alone is not listed; one for a single player alone and one that says nothing are.
    #[test]
    fn the_custom_level_list_leaves_out_levels_without_co_op() {
        let mut vfs = MemoryVfs::new();
        for (id, nfo) in [
            ("both", "LEVEL\nMAP_TYPE = \"DM; COOP;\"\n"),
            ("dm", "LEVEL\nMAP_TYPE = \"DM\"\n"),
            ("silent", "LEVEL\n"),
            ("single", "LEVEL\nMAP_TYPE = \"SINGLE\"\n"),
        ] {
            let dir = format!("content/serioussam2/levels/{id}");
            vfs.insert(&format!("{dir}/{id}.wld"), Vec::new()).unwrap();
            vfs.insert(&format!("{dir}/{id}.nfo"), nfo.as_bytes().to_vec())
                .unwrap();
        }
        let game = GameData::from_vfs(Arc::new(vfs)).unwrap();
        let ids: Vec<String> = Levels::new(Some(game))
            .custom_entries()
            .into_iter()
            .map(|e: PickerEntry| e.id)
            .collect();
        assert_eq!(
            ids[..ids.len() - 1],
            ["both", "silent", "single"],
            "{ids:?}"
        );
    }

    #[test]
    fn the_custom_level_list_is_in_the_order_of_the_world_paths() {
        let mut vfs = MemoryVfs::new();
        let levels = "content/serioussam2/levels";
        // A level directly under the levels folder comes after the episodes by path, though it has no group.
        for dir in ["zz_loose", "02_b/2_1_x", "01_a/1_2_y", "01_a/1_1_z"] {
            let id = dir.rsplit('/').next().unwrap_or(dir);
            vfs.insert(&format!("{levels}/{dir}/{id}.wld"), Vec::new())
                .unwrap();
            vfs.insert(&format!("{levels}/{dir}/{id}.nfo"), b"LEVEL\n".to_vec())
                .unwrap();
        }
        let game = GameData::from_vfs(Arc::new(vfs)).unwrap();
        let ids: Vec<String> = Levels::new(Some(game))
            .custom_entries()
            .into_iter()
            .map(|e: PickerEntry| e.id)
            .collect();
        assert_eq!(ids[..4], ["1_1_z", "1_2_y", "2_1_x", "zz_loose"], "{ids:?}");
        assert_eq!(ids.len(), 5, "the test room stays last");
    }
}
