//! The game's language in the app (T10-085): which language folder is read, and the tables every text goes through.

use super::App;

impl App {
    /// Put the chosen language in force (at start, for another install, and when the options row changed): the string
    /// tables of the HUD and the menus, and the language folder of the long texts.
    pub(super) fn load_language(&mut self) {
        let vfs = self.levels.vfs();
        let locale = crate::strings::locale(vfs, &self.game.language);
        let table = crate::strings::load(vfs, &locale);
        self.levels.set_locale(&locale);
        self.levels.set_strings(table.clone());
        self.hud.set_strings(table.clone());
        self.menu_view.set_strings(table);
        // T03-146: a game in Russian types on the Russian letters first.
        self.keyboard.set_home(locale.eq_ignore_ascii_case("rus"));
    }
}
