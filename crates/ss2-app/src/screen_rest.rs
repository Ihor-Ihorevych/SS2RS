//! When a phone's screen may go dark (T03-168). Android keeps it on by a flag of the window, for a film, a talk, a long copy or
//! a gamepad is no reason to go dark; but a menu or a paused level nobody has touched for a while is.

use super::{App, Phase};

/// Seconds without a word from the player after which a game that stands lets the screen go.
const REST: f32 = 120.0;

/// A frame after a long break is not counted as the break.
const LONGEST_FRAME: f32 = 1.0;

/// How long the game has stood.
#[derive(Debug, Default)]
pub(crate) struct ScreenRest(f32);

impl ScreenRest {
    /// The player did something.
    pub(crate) fn touched(&mut self) {
        self.0 = 0.0;
    }

    /// A frame of `dt` seconds in which the game stands or not. Whether the screen is to be kept on.
    fn keeps_on(&mut self, stands: bool, dt: f32) -> bool {
        self.0 = if stands {
            self.0 + dt.clamp(0.0, LONGEST_FRAME)
        } else {
            0.0
        };
        self.0 < REST
    }
}

impl App {
    /// Nothing goes on that the player, or somebody else, waits for: a menu, a paused level or its statistics, alone.
    pub(super) fn stands(&self) -> bool {
        self.wizard.is_none()
            && self.coop.is_none()
            && !self.coop_wait
            && self.movie.is_none()
            && self.demo.is_none()
            && !self.is_playing()
            && !self.entering()
            && !matches!(self.phase, Some(Phase::Loading(_)))
    }

    /// Once a frame.
    pub(super) fn rest_the_screen(&mut self, dt: f32) {
        let stands = self.stands();
        let on = self.screen_rest.keeps_on(stands, dt);
        ss2_platform::system_ui::keep_screen_on(on);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_game_that_stands_untouched_for_two_minutes_lets_the_screen_go() {
        let mut rest = ScreenRest::default();
        for _ in 0..1000 {
            assert!(rest.keeps_on(false, 1.0), "it is played");
        }
        for _ in 0..119 {
            assert!(rest.keeps_on(true, 1.0));
        }
        rest.touched();
        for _ in 0..119 {
            assert!(rest.keeps_on(true, 1.0), "the player is there");
        }
        assert!(!rest.keeps_on(true, 1.0));
        rest.touched();
        assert!(rest.keeps_on(true, 600.0), "a break is no rest");
        for _ in 0..200 {
            rest.keeps_on(true, 1.0);
        }
        assert!(rest.keeps_on(false, 1.0), "it goes on");
    }
}
