//! The links of the main menu (T10-171): pages outside the game, opened in the player's browser.

use std::borrow::Cow;
use std::time::Instant;

use super::App;

/// The project's Telegram group, the one README.md names.
pub(crate) const TELEGRAM_GROUP: &str = "https://t.me/fd_rep";

/// The project's website: the downloads, how to start, and co-op servers.
pub(crate) const WEBSITE: &str = "https://serioussam2rs.duckdns.org/";

impl App {
    /// Put `text` up for a few seconds over whatever is on the screen: a line in big letters, and a second one in small ones.
    pub(super) fn tell(&mut self, text: impl Into<Cow<'static, str>>) {
        let text = text.into();
        // T10-151: our own sentences, in the language in force.
        let text = match ss2_ui::own_text::say(self.hud.strings(), &text) {
            Cow::Owned(said) => Cow::Owned(said),
            Cow::Borrowed(_) => text,
        };
        self.notice = Some((text, Instant::now() + crate::write_trouble::NOTICE_SHOWN));
    }

    /// "Telegram Group" of the main menu. Where nothing opens the link the player gets the address to type. A phone first asks
    /// whether to send a report instead (T03-123): there its log can be had in no other way.
    pub(super) fn open_group(&mut self) {
        if ss2_platform::system_ui::system_ui().is_some_and(|ui| ui.ask_about_group(TELEGRAM_GROUP))
        {
            return;
        }
        if !ss2_platform::link::open_link(TELEGRAM_GROUP) {
            self.tell(format!(
                "The Telegram group: {}\nThe link could not be opened from here.",
                TELEGRAM_GROUP.trim_start_matches("https://")
            ));
        }
    }

    /// "Website" of the main menu (T10-229). Where nothing opens the link the player gets the address to type.
    pub(super) fn open_website(&mut self) {
        if !ss2_platform::link::open_link(WEBSITE) {
            self.tell(format!(
                "The website: {}\nThe link could not be opened from here.",
                WEBSITE.trim_start_matches("https://").trim_end_matches('/')
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The game, the README and the page for contributors name the same group.
    #[test]
    fn the_group_is_the_one_the_readme_names() {
        let readme = include_str!("../../../README.md");
        assert!(readme.contains(&format!("]({TELEGRAM_GROUP})")));
    }

    /// An address of other characters would never open (`is_plain_https`).
    #[test]
    fn the_links_of_the_menu_can_be_opened() {
        for link in [TELEGRAM_GROUP, WEBSITE] {
            assert!(ss2_platform::link::is_plain_https(link), "{link}");
        }
    }
}
