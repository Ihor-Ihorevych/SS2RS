//! Netricsa's page in the running game (T10-008, T10-052): the key that opens and closes it, what stands still
//! while it is open, how it scrolls, and what it is given: the objective list and the level's statistics and
//! description.
//!
//! The key is the "display Netricsa" command of the player's profile (Tab in the standard bindings,
//! `crate::controls::DISPLAY_NETRICSA`); in single player it opens the page and the next press closes it. Escape and
//! the pad's Start also close it (they do not open the pause menu from it). **From the original:** the world stands
//! still while the page is open: the game loop pauses the simulation locally whenever the local player's Netricsa
//! screen (or the weapon menu) is active. The Use key (and Enter) switches the left box between the statistics and
//! the description (`HC_NETRICSA_USE`); the arrows and the wheel scroll the objectives, the page keys the
//! description.

use ss2_game::entities::{GameplayWorld, ObjectiveState};
use ss2_platform_api::{Binding, GamepadButton, InputEvent, KeyCode};
use ss2_ui::hud::{NetricsaLevel, ObjectiveLine};
use ss2_ui::l10n::StringTable;

use super::{App, Phase};
use crate::controls::{DISPLAY_NETRICSA, USE};
use crate::level_end::difficulty_string;

/// The objectives the page lists: every one that was started, newest slot first (`listed_objectives`), with its
/// added text; one without a text is left out. An accomplished or failed one is dimmed.
pub(crate) fn objective_lines(world: &GameplayWorld, strings: &StringTable) -> Vec<ObjectiveLine> {
    world
        .listed_objectives()
        .into_iter()
        .filter_map(|(id, objective)| {
            let line = crate::strings::script_line(strings, world.objective_text(id));
            let text = line.trim();
            (!text.is_empty()).then(|| ObjectiveLine {
                text: text.to_owned(),
                dimmed: objective.state != ObjectiveState::Activated,
            })
        })
        .collect()
}

/// What the page tells of the level: its name and description, and the statistics of the play so far.
pub(crate) fn level_info(
    session: &ss2_game::play::PlaySession,
    name: &str,
    description: String,
    par_seconds: u32,
    strings: &StringTable,
) -> NetricsaLevel {
    let level = session.level_statistics(par_seconds);
    NetricsaLevel {
        name: name.to_owned(),
        description,
        score: level.score,
        difficulty: strings
            .translate(difficulty_string(level.difficulty))
            .into_owned(),
        kills: level.kills,
        lives: level.lives,
        secrets: level.secrets,
        secrets_total: level.secrets_total,
        playing_seconds: level.playing_seconds,
        par_seconds: level.par_seconds,
    }
}

/// A list to look at when a level screenshot has no objective yet (`--netricsa`): a layout aid, never shown in play.
pub(crate) fn sample_lines() -> Vec<ObjectiveLine> {
    let line = |text: &str, dimmed| ObjectiveLine {
        text: text.to_owned(),
        dimmed,
    };
    vec![
        line("Find a way across the river and reach the village.", false),
        line(
            "Destroy the gun emplacements that guard the bridge so that the way is open for the rest of the squad.",
            false,
        ),
        line("Rescue the villagers.", true),
        line("Open the gate.", true),
    ]
}

/// A level to look at when a level screenshot opens the page (`--netricsa`): the level's own name and description
/// with made-up numbers; a layout aid, never shown in play.
pub(crate) fn sample_level(name: &str, description: String) -> NetricsaLevel {
    NetricsaLevel {
        name: crate::play::display_name(name).to_owned(),
        description,
        score: 12_500,
        difficulty: "NORMAL".to_owned(),
        kills: 37,
        lives: Some(3),
        secrets: 1,
        secrets_total: 4,
        playing_seconds: 754,
        par_seconds: 600,
    }
}

/// Whether the level's own sound (music, ambience, voices, weapon loops) is heard: in the original the local pause that
/// Netricsa's page brings suspends the sound list as the pause menu does, so it falls silent while the page is open.
pub(super) fn world_sound_heard(playing: bool, netricsa_open: bool) -> bool {
    playing && !netricsa_open
}

impl App {
    /// Whether Netricsa's page is open.
    pub(super) fn netricsa_open(&self) -> bool {
        self.hud.netricsa_open()
    }

    /// The display key: open the page with the objectives as they are now, or close it.
    pub(super) fn toggle_netricsa(&mut self) {
        if self.netricsa_open() {
            self.hud.close_netricsa();
            return;
        }
        let Some(Phase::Playing(playing)) = &self.phase else {
            return;
        };
        let lines = objective_lines(playing.session.gameplay(), self.hud.strings());
        let level = level_info(
            &playing.session,
            self.levels.name_of(&playing.level_id).as_str(),
            self.levels.description_of(&playing.level_id),
            self.levels.par_seconds(&playing.level_id),
            self.hud.strings(),
        );
        self.hud.open_netricsa(lines, level);
        // What was held (a walking key) must not stay held while the world stands.
        self.controls.release_all();
    }

    /// An input while the page is open: the display key, Escape and Start close it, the arrows, the page keys, the
    /// wheel and the pad's D-pad scroll it; nothing reaches the game.
    pub(super) fn netricsa_input(&mut self, input: &InputEvent) {
        match *input {
            InputEvent::Key {
                key: KeyCode::Escape,
                pressed: true,
                ..
            }
            | InputEvent::GamepadButton {
                button: GamepadButton::Start,
                pressed: true,
                ..
            } => self.hud.close_netricsa(),
            InputEvent::Key {
                key,
                pressed: true,
                repeat,
            } => {
                if !repeat && self.controls.is_bound(DISPLAY_NETRICSA, Binding::Key(key)) {
                    self.hud.close_netricsa();
                } else if !repeat
                    && (key == KeyCode::Enter || self.controls.is_bound(USE, Binding::Key(key)))
                {
                    self.hud.toggle_netricsa_left();
                } else if let Some(lines) = description_scroll_of_key(key) {
                    self.hud.scroll_netricsa_description(lines);
                } else if let Some(lines) = scroll_of_key(key) {
                    self.hud.scroll_netricsa(lines);
                }
            }
            InputEvent::GamepadButton {
                button,
                pressed: true,
                ..
            } => {
                if self
                    .controls
                    .is_bound(DISPLAY_NETRICSA, Binding::GamepadButton(button))
                {
                    self.hud.close_netricsa();
                } else if self.controls.is_bound(USE, Binding::GamepadButton(button)) {
                    self.hud.toggle_netricsa_left();
                } else if button == GamepadButton::DPadUp {
                    self.hud.scroll_netricsa(-1);
                } else if button == GamepadButton::DPadDown {
                    self.hud.scroll_netricsa(1);
                }
            }
            InputEvent::Scroll { dy, .. } => {
                if dy > 0.0 {
                    self.hud.scroll_netricsa(-WHEEL_LINES);
                } else if dy < 0.0 {
                    self.hud.scroll_netricsa(WHEEL_LINES);
                }
            }
            _ => {}
        }
    }
}

/// Lines a wheel notch scrolls.
const WHEEL_LINES: i32 = 3;
/// Lines the page keys scroll.
const PAGE_LINES: i32 = 8;

/// How far a key scrolls the objective list (negative: up).
fn scroll_of_key(key: KeyCode) -> Option<i32> {
    match key {
        KeyCode::ArrowUp => Some(-1),
        KeyCode::ArrowDown => Some(1),
        KeyCode::Home => Some(-10_000),
        KeyCode::End => Some(10_000),
        _ => None,
    }
}

/// How far a key scrolls the level description (negative: up).
fn description_scroll_of_key(key: KeyCode) -> Option<i32> {
    match key {
        KeyCode::PageUp => Some(-PAGE_LINES),
        KeyCode::PageDown => Some(PAGE_LINES),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_level_is_silent_while_netricsa_is_open() {
        use super::world_sound_heard;
        assert!(world_sound_heard(true, false));
        assert!(!world_sound_heard(true, true));
        assert!(!world_sound_heard(false, false));
    }

    use super::*;

    #[test]
    fn the_scroll_keys_go_up_and_down_and_nothing_else_does() {
        assert_eq!(scroll_of_key(KeyCode::ArrowUp), Some(-1));
        assert_eq!(scroll_of_key(KeyCode::ArrowDown), Some(1));
        assert_eq!(scroll_of_key(KeyCode::PageDown), None);
        assert_eq!(scroll_of_key(KeyCode::W), None);
        assert!(description_scroll_of_key(KeyCode::PageDown) > Some(1));
        assert!(description_scroll_of_key(KeyCode::PageUp) < Some(-1));
        assert_eq!(description_scroll_of_key(KeyCode::ArrowUp), None);
    }
}
