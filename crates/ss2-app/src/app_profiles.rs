//! The profile list (T10-094): "Single Player" of the original's main menu opens it, the way the original's menu
//! does, and choosing a profile there opens the single player screen. The screen is `ss2_ui::profile_screen`; the
//! profiles themselves are [`crate::profiles::ProfileStore`]. This is the part that makes, renames and deletes the
//! profiles on disk and that puts the chosen profile's settings, key bindings and saves in force.
//!
//! A profile carries the player's own choices: the key bindings, the gameplay and crosshair options and the
//! difficulty, and the saves. The window, display (gamma), graphics and sound options stay as they are when another profile is
//! chosen (the original keeps those in its own options file, not in the profile).

use ss2_core::settings::Settings;
use ss2_platform_api::{InputEvent, KeyCode};
use ss2_ui::ScreenId;
use ss2_ui::UiInput;
use ss2_ui::options_panel::OptionsPanel;
use ss2_ui::profile_hub::HubLink;
use ss2_ui::profile_screen::{ProfileCommand, ProfileScreen};

use super::{App, MenuCommand, controls, options};
use crate::touch_overlay::TouchPrefs;

/// The caption of the options page of the keyboard and mouse controls (and the controller's one row), and of the page of the profile's game options.
const CONTROLS_PAGE: &str = "CONTROLS";
const CONTROLLER_PAGE: &str = "CONTROLLER";
const GAME_PAGE: &str = "GAME OPTIONS";

/// T10-095: where the page of the player's settings went while a page of another screen is up, and what comes back.
#[derive(Default)]
pub(super) struct ProfileTrip {
    /// The profile list with the page of settings over it, set aside while one of the screens it links to is up.
    stash: Option<ProfileScreen>,
    /// The options page that opens straight (its caption and the row to focus), until the options screen is built; `Some` after that too while it shows.
    options: Option<(&'static str, Option<&'static str>)>,
    /// Whether the screen up is the options screen (the other is the page of characters).
    via_options: bool,
}

impl ProfileTrip {
    /// Open the page the trip is for on a new options `panel`.
    pub(super) fn open_page(&mut self, panel: &mut OptionsPanel) {
        if let Some((title, row)) = self.options.take() {
            panel.open_direct(title, row);
        }
    }
}

impl App {
    /// "Profile Settings": the profile list, whose choice opens the page of that player's settings (T10-095).
    pub(super) fn open_profile_settings(&mut self) {
        let (names, active) = match &self.profiles {
            Some(store) => (store.names(), store.active()),
            None => (Vec::new(), 0),
        };
        let mut screen = ProfileScreen::for_settings(names, active);
        screen.set_kept(Some(0));
        // Over a game the page is that of the profile in play, with no list to change profiles on.
        if matches!(
            self.menu.screen(),
            ScreenId::Pause
                | ScreenId::PauseOriginal
                | ScreenId::PauseHost
                | ScreenId::PauseServer
                | ScreenId::PauseServerLevels
        ) {
            screen.open_settings_only();
        } else if self.profiles.is_none() {
            // With nowhere to keep profiles there is nothing to choose: the page opens at once.
            screen.open_settings();
        }
        self.profile_screen = Some(screen);
    }

    /// T09-855: the level is left, or another begins: the page of the player's settings closes, and so does the way back
    /// to it from a page it had opened.
    pub(super) fn forget_profile_pages(&mut self) {
        let trip = std::mem::take(&mut self.profile_trip);
        if trip.stash.is_some() && !trip.via_options {
            self.coop_screen = None;
        }
        self.profile_screen = None;
    }

    /// Back from an options page or the page of characters that the page of settings opened: show the page of settings again.
    pub(super) fn profile_trip_return(&mut self) {
        let trip = &mut self.profile_trip;
        if trip.via_options && trip.stash.is_some() && self.menu.screen() != ScreenId::Options {
            trip.via_options = false;
            trip.options = None;
            self.profile_screen = trip.stash.take();
        }
    }

    /// The page of characters was left: keep the character chosen and show the page of settings again.
    pub(super) fn profile_characters_back(&mut self) {
        if self.profile_trip.via_options {
            return;
        }
        let Some(stash) = self.profile_trip.stash.take() else {
            return;
        };
        if let Some(screen) = &self.coop_screen
            && let Some(look) = self.coop_ux.looks.get(screen.chosen_character())
        {
            self.coop_ux.prefs.character = Some(look.clone()).filter(|l| !l.is_empty());
            self.coop_ux.save_prefs();
            self.wear_chosen_character();
        }
        self.profile_screen = Some(stash);
    }

    /// T09-783: the character chosen on the page takes effect in the game that is running, at once. Single player and a
    /// host's own seat take it into the session (the roster tells the clients: a change is told at once, no new message);
    /// a guest keeps it for [`crate::coop_app::CoopApp`], which asks the host for it every second until the host's
    /// roster says so (the same ask as at joining), so the host decides what everybody sees.
    pub(super) fn wear_chosen_character(&mut self) {
        let look = self.coop_ux.prefs.character.clone().unwrap_or_default();
        if let Some(coop) = &mut self.coop {
            coop.set_look(Some(&look));
            if coop.is_client() || self.dedicated.is_some() {
                return;
            }
        }
        if let Some(super::Phase::Playing(playing)) = &mut self.phase {
            let me = playing.session.local_player();
            playing.session.set_player_look(me, &look);
        }
    }

    /// A link of the page of settings: the screen it opens takes the place of the list until it is left.
    fn open_profile_link(&mut self, link: HubLink) {
        match link {
            HubLink::ChangeName => {}
            HubLink::Controls => self.profile_options_page(CONTROLS_PAGE, None),
            // Stand-in: the original's page has presets of the axes and buttons; ours has the dead zone and every button.
            HubLink::Controller => self.profile_options_page(CONTROLLER_PAGE, None),
            // Stand-in: the original's page of the profile's input and view options is the game options page here.
            HubLink::Advanced => self.profile_options_page(GAME_PAGE, None),
            HubLink::Characters => self.profile_characters(),
        }
    }

    fn profile_options_page(&mut self, title: &'static str, row: Option<&'static str>) {
        self.profile_trip.stash = self.profile_screen.take();
        self.profile_trip.options = Some((title, row));
        self.profile_trip.via_options = true;
        let commands = self.menu.open_options_screen();
        self.run_menu_commands(commands);
    }

    fn profile_characters(&mut self) {
        self.open_coop_menu();
        if self.coop_ux.looks.len() < 2 {
            self.coop_screen = None;
            if let Some(screen) = &mut self.profile_screen {
                screen.show_message("There is only one character to choose.");
            }
            return;
        }
        if let Some(screen) = &mut self.coop_screen {
            screen.pick_character_only();
        }
        self.profile_trip.stash = self.profile_screen.take();
        self.profile_trip.via_options = false;
    }

    /// "Single Player": show the profile list, or go straight on when there is nowhere to keep profiles.
    pub(super) fn open_profiles(&mut self) {
        let Some(store) = &self.profiles else {
            self.menu.open_single();
            return;
        };
        let mut screen = ProfileScreen::new(store.names(), store.active());
        screen.set_kept(Some(0));
        self.profile_screen = Some(screen);
    }

    /// An input while the list is up.
    pub(super) fn profiles_input(&mut self, input: UiInput) {
        let Some(command) = self.profile_screen.as_mut().and_then(|s| s.handle(input)) else {
            return;
        };
        self.profile_command(command);
    }

    /// Keys and typed text while the name popup is up: they type, they do not navigate. F12 still takes a screenshot.
    pub(super) fn profile_naming_input(&mut self, input: &InputEvent) {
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
            .profile_screen
            .as_mut()
            .and_then(|screen| screen.handle_typing(input))
        else {
            return;
        };
        self.profile_command(command);
    }

    /// The keys of the list that are not navigation: Insert makes a profile and Delete deletes the focused one (the name is changed on the page of
    /// the player's settings). `true` when the key was one of them.
    pub(super) fn profile_key(&mut self, key: KeyCode) -> bool {
        let Some(screen) = self.profile_screen.as_mut() else {
            return false;
        };
        match key {
            KeyCode::Insert => screen.begin_new(),
            KeyCode::Delete => screen.begin_delete(),
            _ => return false,
        }
        true
    }

    /// Whether the name popup of the list is up (the keyboard then types).
    pub(super) fn profile_naming(&self) -> bool {
        self.profile_screen
            .as_ref()
            .is_some_and(ProfileScreen::naming)
    }

    /// What the list asked for.
    fn profile_command(&mut self, command: ProfileCommand) {
        match command {
            ProfileCommand::Back => self.profile_screen = None,
            ProfileCommand::Choose(index)
                if self
                    .profile_screen
                    .as_ref()
                    .is_some_and(ProfileScreen::is_for_settings) =>
            {
                self.use_profile(index);
                self.profiles_changed(index);
                if let Some(screen) = &mut self.profile_screen {
                    screen.open_settings();
                }
            }
            ProfileCommand::Open(link) => self.open_profile_link(link),
            ProfileCommand::Choose(index) => {
                self.profile_screen = None;
                self.use_profile(index);
                self.menu.open_single();
            }
            ProfileCommand::Create(name) => {
                let made = self.profiles.as_mut().map(|s| s.create(&name));
                match made {
                    Some(Ok(index)) => self.profiles_changed(index),
                    Some(Err(problem)) => self.profile_problem(problem),
                    None => {}
                }
            }
            ProfileCommand::Rename(index, name) => {
                let renamed = self.profiles.as_mut().map(|s| s.rename(index, &name));
                match renamed {
                    Some(Ok(())) => self.profiles_changed(index),
                    Some(Err(problem)) => self.profile_problem(problem),
                    None => {}
                }
            }
            ProfileCommand::Delete(index) => {
                let was_in_use = self.profiles.as_ref().is_some_and(|s| s.active() == index);
                let deleted = self.profiles.as_mut().map(|s| s.delete(index));
                match deleted {
                    Some(Ok(())) => {
                        if was_in_use {
                            // The store went back to the first profile: its files are the ones in force now.
                            self.load_profile(0);
                        }
                        self.profiles_changed(index);
                    }
                    Some(Err(problem)) => self.profile_problem(problem),
                    None => {}
                }
            }
        }
    }

    fn profile_problem(&mut self, problem: ss2_ui::profile_screen::ProfileProblem) {
        if let Some(screen) = &mut self.profile_screen {
            screen.show_problem(problem);
        }
    }

    /// The store changed: show its names, the focus on row `focus`.
    fn profiles_changed(&mut self, focus: usize) {
        let Some(store) = &self.profiles else {
            return;
        };
        let (names, active) = (store.names(), store.active());
        if let Some(screen) = &mut self.profile_screen {
            screen.set_profiles(names, active, focus);
        }
    }

    /// Play as profile `index`: its settings, key bindings and saves are in force from now on, and it is the profile
    /// the next start opens with.
    fn use_profile(&mut self, index: usize) {
        let Some(store) = self.profiles.as_mut() else {
            return;
        };
        if store.active() == index {
            return;
        }
        store.set_active(index);
        self.load_profile(index);
    }

    /// Put the files of profile `index` in force. What the player changes from now on is saved there.
    fn load_profile(&mut self, index: usize) {
        // What waited for a slider to be let go belongs to the profile that is left.
        self.write_waiting_files(true);
        let Some(store) = &self.profiles else {
            return;
        };
        let paths = store.paths(index);
        let dir = paths.settings.parent().map(std::path::Path::to_path_buf);
        self.bindings_path = dir.as_ref().map(|d| d.join("bindings.toml"));
        let options_path = options::options_file(&paths.settings);
        self.options_path = Some(options_path.clone());
        self.save_dir = Some(paths.saves);
        self.mods_page.store = dir.as_deref().map(crate::mod_choice::store_path);
        self.coop_ux.turn_to(&paths.settings);
        self.coop_name = None;
        self.apply_net_prefs();
        self.turn_touch_to(dir.map(|d| d.join("touch.toml")));

        let core = Settings::load_from(&paths.settings);
        let mut loaded = options::load(&core, Some(&options_path));
        let imported = self
            .levels
            .vfs()
            .map(controls::import_profile)
            .unwrap_or_default();
        apply_original_mouse(&mut loaded, &imported);
        let from_file = loaded.game.clone();
        // The window, the screen's gamma ramp, the graphics and the sound stay as they are in the window now.
        let mut game = loaded.game;
        game.video = self.game.video.clone();
        game.display = self.game.display;
        game.quality = self.game.quality.clone();
        game.audio = self.game.audio;
        game.output_device = self.game.output_device.clone();

        let keys = self
            .key_defaults
            .clone()
            .load_over(self.bindings_path.as_deref());
        self.controls.set_keys(keys);
        let mut shown = self.state.settings.clone();
        game.write_core(&mut shown);
        let mut effects = self.state.apply(MenuCommand::SettingsChanged(shown));
        effects.set_fullscreen = None;
        // The files are written only where this changes what they hold.
        effects.save_settings = self.state.settings != core;
        if game != from_file {
            options::save_telling(&options_path, &game);
        }
        self.game = game;
        self.load_language();
        self.settings_path = Some(paths.settings);
        // The command line was for the profile that was in use at start (T10-193).
        self.on_disk = crate::on_disk::OnDisk::nothing(&self.state.settings);
        self.crosshair = self.profile_crosshair.chosen(&self.game.crosshair);
        self.settings_in_force();
        self.run_effects(effects);
        // The profile may play with other mods.
        match self.switch_mods() {
            Ok(notices) => notices.iter().for_each(|n| tracing::warn!("{n}")),
            Err(e) => tracing::warn!("the profile's mods could not be mounted: {e}"),
        }
        self.refresh_continue();
    }

    /// The touch controls of the profile whose `touch.toml` is at `path` (T10-222). A profile that has none yet keeps the buttons as
    /// they are on the screen now, as it keeps the window and the graphics, and has them written down.
    fn turn_touch_to(&mut self, path: Option<std::path::PathBuf>) {
        self.touch_path = path;
        let file = self.touch_path.as_deref();
        match file.and_then(|path| std::fs::read_to_string(path).ok()) {
            Some(text) => {
                let phone = cfg!(target_os = "android");
                let env = |name: &str| std::env::var(name).ok();
                let prefs = TouchPrefs::from(Some(&text), &env, phone);
                self.touch_prefs.settings = prefs.settings;
                self.touch_prefs.layout = prefs.layout;
                self.touch_arranged = Default::default();
                if let Some(controls) = &mut self.touch_controls {
                    controls.set_settings(prefs.settings);
                }
            }
            None if self.touch_prefs.enabled => self.save_touch_prefs(),
            None => {}
        }
    }
}

/// The original's own mouse (`Sam2.ini`) for a profile that has chosen none yet.
pub(super) fn apply_original_mouse(loaded: &mut options::Loaded, imported: &controls::Imported) {
    if loaded.mouse_chosen {
        return;
    }
    let (low, high) = ss2_game::settings::SENSITIVITY_RANGE;
    let gameplay = &mut loaded.game.gameplay;
    if let Some(s) = imported.sensitivity {
        gameplay.mouse_sensitivity = s.clamp(low, high);
    }
    if let Some(invert) = imported.invert {
        gameplay.invert_mouse = invert;
    }
    if let Some(smoothing) = imported.smoothing {
        gameplay.mouse_smoothing = smoothing;
    }
}
