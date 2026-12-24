//! The console's cheat commands (`ss2_game::cheats`, T10-134) applied to the level: in the single-player game only.
//! A co-op game, hosted or joined, and a dedicated server allow none.

use ss2_game::cheats::{CheatFlags, CheatRequest};
use ss2_game::play::Mode;
use ss2_ui::CheatButton;
use ss2_ui::devconsole::LineKind;

use super::{App, Phase};

impl App {
    /// F1 over the pause menu (T10-157): the cheat panel, when `sv_cheats` is on and the game is
    /// not a co-op one.
    pub(super) fn open_cheats_page(&mut self) -> bool {
        let locked = self.coop.is_some() || self.coop_wait || self.dedicated.is_some();
        // T09-855: nor under a page that lies over the pause menu.
        let covered = self.profile_screen.is_some() || self.coop_screen.is_some();
        !locked && !covered && self.dev.cheats_on() && self.menu.open_cheats()
    }

    /// How fast the world runs now (T09-817): the time commands' factor, in a single-player game with cheats on.
    pub(super) fn time_factor(&mut self) -> f32 {
        if !self.developer_on() {
            return 1.0;
        }
        self.dev.cheats().time_factor()
    }

    /// T11-005: whether the developer's layers may be drawn: `sv_cheats` on, and not a co-op
    /// game.
    pub(super) fn developer_on(&self) -> bool {
        let locked = self.coop.is_some() || self.coop_wait || self.dedicated.is_some();
        !locked && self.dev.cheats_on()
    }

    /// The console's `inspect` (T11-005).
    pub(super) fn print_inspect(&mut self) {
        let said = match &self.phase {
            Some(Phase::Playing(playing)) if self.developer_on() => {
                Ok(crate::dev_layers::inspect(&playing.session))
            }
            _ => Err("inspect needs sv_cheats 1 and a single-player level".to_owned()),
        };
        match said {
            Ok(text) => self.dev.print(text, LineKind::Output),
            Err(text) => self.dev.print(text, LineKind::Error),
        }
    }

    /// A button of the cheat panel: the console's own command, so the two share their rules.
    pub(super) fn cheat_button(&mut self, button: CheatButton) {
        self.dev.run(match button {
            CheatButton::Health => "give health 1000",
            CheatButton::GiveAll => "give all",
            CheatButton::God => "god",
            CheatButton::KillAll => "killall",
            CheatButton::Ghost => "noclip",
        });
    }

    /// One frame: what the cheat commands asked for, and the switches onto the session (a new level
    /// or a loaded game is a new one).
    pub(super) fn cheats_tick(&mut self) {
        let locked = self.coop.is_some() || self.coop_wait || self.dedicated.is_some();
        self.dev.cheats().set_locked(locked);
        let requests = self.dev.cheats().take_requests();
        let allowed = !locked && self.dev.cheats_on();
        let Some(Phase::Playing(playing)) = &mut self.phase else {
            // God and notarget are switches: they hold for the next level. The rest is not kept.
            if requests
                .iter()
                .any(|r| !matches!(r, CheatRequest::SetGod(_) | CheatRequest::SetNotarget(_)))
            {
                self.dev.cheats().set_noclip_flag(false);
                self.dev.print(
                    "no level is running: nothing done".to_owned(),
                    LineKind::Error,
                );
            }
            return;
        };
        for request in requests {
            let said = match request {
                // The switches are put on the session below.
                CheatRequest::SetGod(_) | CheatRequest::SetNotarget(_) => continue,
                CheatRequest::SetNoclip(on) if playing.session.cheat_flying(on) => continue,
                CheatRequest::SetNoclip(_) => Err("not while dead or at the wheel".to_owned()),
                CheatRequest::Give { item, amount } => {
                    playing
                        .session
                        .cheat_give(playing.weapons.as_mut(), &item, amount)
                }
                CheatRequest::KillAll => Ok(format!(
                    "{} enemies killed",
                    playing.session.cheat_kill_all()
                )),
                CheatRequest::SkipLevel if playing.session.cheat_skip_level() => continue,
                CheatRequest::SkipLevel => Err("this level names no next level".to_owned()),
                CheatRequest::Spawn { class, count } => playing.session.cheat_spawn(&class, count),
            };
            match said {
                Ok(text) => self.dev.print(text, LineKind::Output),
                Err(text) => self.dev.print(text, LineKind::Error),
            }
        }
        let flags = if allowed {
            self.dev.cheats().flags()
        } else {
            CheatFlags::default()
        };
        playing.session.set_cheats(flags.god, flags.notarget);
        if allowed && self.dev.cheats().time_factor() != 1.0 {
            playing.session.cheat_time();
        }
        self.dev
            .cheats()
            .set_noclip_flag(playing.session.mode() == Mode::Fly);
    }
}

#[cfg(test)]
#[path = "app_cheats_tests.rs"]
mod tests;
