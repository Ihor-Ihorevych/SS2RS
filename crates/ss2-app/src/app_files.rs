//! When the options reach the files (T10-193): at once, except while a slider is in the player's hand (they are written when it is let go), and except
//! the display under its countdown and the command line's values (`crate::on_disk`), which the files do not get.

use super::App;
use crate::options;

/// What the options screen says under the Difficulty row of a guest in a co-op game: the host's difficulty is the game's.
pub(crate) const GUEST_DIFFICULTY_HINT: &str = "In a friend's co-op game the host's difficulty holds. This is the difficulty of your own next game.";
/// The rules of a game that a guest sees and cannot change (T10-205).
pub(crate) const GUEST_RULES: [&str; 6] = [
    "rocket_jumping",
    "infinite_ammo",
    "use_lives",
    "max_lives",
    "enemy_multiplier",
    "extra_enemy_strength",
];
pub(crate) const GUEST_RULE_HINT: &str =
    "In a friend's co-op game the host's rule holds. This is for your own next game.";
/// The option "Sprint" is for a key or a pad's button (T10-205).
pub(crate) const TOUCH_SPRINT_HINT: &str =
    "For a key or a gamepad's button. The RUN button on the screen always switches.";

impl App {
    /// Whether the player is holding a slider of the options screen: what it sets is in force at every step, and the files wait for the let-go.
    pub(super) fn slider_in_hand(&self) -> bool {
        self.menu.options_dragging()
    }

    /// `options.toml` has a change to keep.
    pub(super) fn save_options_file(&mut self) {
        if self.slider_in_hand() {
            self.unwritten.options = true;
            self.unwritten.started();
        } else {
            self.write_options_file();
        }
    }

    /// `settings.toml` has a change to keep.
    pub(super) fn save_settings_file(&mut self) {
        if self.slider_in_hand() {
            self.unwritten.settings = true;
            self.unwritten.started();
        } else {
            self.write_settings_file();
        }
    }

    /// `touch.toml` has a change to keep.
    pub(super) fn save_touch_file(&mut self) {
        if self.slider_in_hand() {
            self.unwritten.touch = true;
            self.unwritten.started();
        } else {
            self.save_touch_prefs();
        }
    }

    /// `coop.toml` has a change to keep.
    pub(super) fn save_coop_file(&mut self) {
        if self.slider_in_hand() {
            self.unwritten.coop = true;
            self.unwritten.started();
        } else {
            self.coop_ux.save_prefs();
        }
    }

    fn write_options_file(&mut self) {
        if let Some(path) = &self.options_path {
            options::save_kept_telling(path, &self.game, &mut self.on_disk);
        }
    }

    fn write_settings_file(&mut self) {
        let Some(path) = &self.settings_path else {
            return;
        };
        let core = self.on_disk.core(&self.state.settings, &self.game);
        crate::write_trouble::report(
            crate::write_trouble::Kind::Settings,
            path,
            core.save_to(path),
        );
    }

    /// Write what waited for a slider to be let go, when it is (or has been long in the hand); `ending` writes it in any case, as the game ends or goes to
    /// the background.
    pub(super) fn write_waiting_files(&mut self, ending: bool) {
        if !(self.unwritten.due(self.slider_in_hand()) || ending && self.unwritten.any()) {
            return;
        }
        let waiting = self.unwritten.take();
        if waiting.options {
            self.write_options_file();
        }
        if waiting.settings {
            self.write_settings_file();
        }
        if waiting.touch {
            self.save_touch_prefs();
        }
        if waiting.coop {
            self.coop_ux.save_prefs();
        }
    }

    /// The things that wait for the options screen to be free of a question: a countdown that is answered lets the files have the display it chose, and a
    /// language that changed has the screen's captions written again.
    pub(super) fn settle_options(&mut self) {
        let confirming = self
            .menu
            .options_screen()
            .is_some_and(ss2_ui::settings_model::SettingsScreen::is_confirming);
        if confirming {
            return;
        }
        if self.on_disk.release_display() {
            self.save_options_file();
            self.save_settings_file();
        }
        if std::mem::take(&mut self.relabel_options) && self.menu.options_panel().is_some() {
            self.open_options_in_place();
        }
    }
}
