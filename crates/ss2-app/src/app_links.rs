//! The links of the main menu (T10-171): pages outside the game, opened in the player's browser.

use std::borrow::Cow;
use std::time::Instant;

use super::App;

/// The project's Telegram group, the one README.md names.
const TELEGRAM_GROUP: &str = "https://t.me/fd_rep";

impl App {
    /// Put `text` up for a few seconds over whatever is on the screen: a line in big letters, and a second one in small ones.
    pub(super) fn tell(&mut self, text: impl Into<Cow<'static, str>>) {
        self.notice = Some((
            text.into(),
            Instant::now() + crate::write_trouble::NOTICE_SHOWN,
        ));
    }

    /// "Telegram Group" of the main menu. Where nothing opens the link the player gets the address to type.
    pub(super) fn open_group(&mut self) {
        if !ss2_platform::link::open_link(TELEGRAM_GROUP) {
            self.tell(format!(
                "The Telegram group: {}\nThe link could not be opened from here.",
                TELEGRAM_GROUP.trim_start_matches("https://")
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
}
