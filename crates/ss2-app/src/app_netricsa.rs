//! Netricsa's mission page in the running game (T10-008): the key that opens and closes it, what stands still
//! while it is open, how it scrolls, and the objective list it is given.
//!
//! The key is the "display Netricsa" command of the player's profile (Tab in the standard bindings,
//! `crate::controls::DISPLAY_NETRICSA`); in single player it opens the page and the next press closes it. Escape and
//! the pad's Start also close it (they do not open the pause menu from it). **Stand-in:** the world stands still
//! while the page is open, as it does behind the pause menu; whether the original stops it was not found in what was
//! read of it.

use ss2_game::entities::{GameplayWorld, ObjectiveState};
use ss2_platform_api::{Binding, GamepadButton, InputEvent, KeyCode};
use ss2_ui::hud::{ObjectiveLine, strip_key};

use super::{App, Phase};
use crate::controls::DISPLAY_NETRICSA;

/// The objectives the page lists: every one that was started, newest slot first (`listed_objectives`), with its
/// added text; one without a text is left out. An accomplished or failed one is dimmed.
pub(crate) fn objective_lines(world: &GameplayWorld) -> Vec<ObjectiveLine> {
    world
        .listed_objectives()
        .into_iter()
        .filter_map(|(id, objective)| {
            let text = strip_key(world.objective_text(id)).trim();
            (!text.is_empty()).then(|| ObjectiveLine {
                text: text.to_owned(),
                dimmed: objective.state != ObjectiveState::Activated,
            })
        })
        .collect()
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
        let lines = objective_lines(playing.session.gameplay());
        self.hud.open_netricsa(lines);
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

/// How far a key scrolls the list (negative: up).
fn scroll_of_key(key: KeyCode) -> Option<i32> {
    match key {
        KeyCode::ArrowUp => Some(-1),
        KeyCode::ArrowDown => Some(1),
        KeyCode::PageUp => Some(-PAGE_LINES),
        KeyCode::PageDown => Some(PAGE_LINES),
        KeyCode::Home => Some(-10_000),
        KeyCode::End => Some(10_000),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scroll_keys_go_up_and_down_and_nothing_else_does() {
        assert_eq!(scroll_of_key(KeyCode::ArrowUp), Some(-1));
        assert_eq!(scroll_of_key(KeyCode::ArrowDown), Some(1));
        assert!(scroll_of_key(KeyCode::PageDown) > Some(1));
        assert_eq!(scroll_of_key(KeyCode::W), None);
    }
}
