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
//!
//! While a pad is in use the button bar shows its buttons (T10-054): the ones bound to the display and Use
//! actions, and for closing otherwise B, the picture the original's pad page has there, so B closes it too.

use ss2_core::input::NavInput;
use ss2_game::entities::{GameplayWorld, ObjectiveState};
use ss2_platform_api::{Binding, GamepadAxis, GamepadButton, InputEvent, KeyCode, MouseButton};
use ss2_ui::hud::{NetricsaLevel, ObjectiveLine, PadPicture, PadPrompts};
use ss2_ui::l10n::StringTable;

use super::{App, Phase};
use crate::controls::{DISPLAY_NETRICSA, KeyMap, USE};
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

/// The original's picture of a pad button, if it has one.
fn picture_of(binding: Binding) -> Option<PadPicture> {
    let Binding::GamepadButton(button) = binding else {
        return None;
    };
    Some(match button {
        GamepadButton::South => PadPicture::A,
        GamepadButton::East => PadPicture::B,
        GamepadButton::West => PadPicture::X,
        GamepadButton::North => PadPicture::Y,
        GamepadButton::DPadUp => PadPicture::Up,
        GamepadButton::DPadDown => PadPicture::Down,
        GamepadButton::DPadLeft => PadPicture::Left,
        GamepadButton::DPadRight => PadPicture::Right,
        _ => return None,
    })
}

/// Whether B closes the page: it does unless the player uses it to switch the left box.
fn east_closes(keys: &KeyMap) -> bool {
    !keys.has(USE, Binding::GamepadButton(GamepadButton::East))
}

/// The buttons the page's bar shows for a pad with these bindings.
pub(crate) fn pad_prompts(keys: &KeyMap) -> PadPrompts {
    let pictured = |action| keys.bindings(action).iter().find_map(|b| picture_of(*b));
    PadPrompts {
        exit: pictured(DISPLAY_NETRICSA).or_else(|| east_closes(keys).then_some(PadPicture::B)),
        toggle: pictured(USE),
    }
}

/// Whether the level's own sound (music, ambience, voices, weapon loops) is heard: in the original the local pause that
/// Netricsa's page and the console bring suspends the sound list as the pause menu does, so it falls silent while one of
/// them is up. `console_holds` is the console open in a game of one's own (a network game is not paused by it).
/// `shared` is a co-op level: the original pauses nothing in a network game, so no screen over it silences it (T09-853).
pub(super) fn world_sound_heard(
    playing: bool,
    netricsa_open: bool,
    console_holds: bool,
    shared: bool,
) -> bool {
    shared || (playing && !netricsa_open && !console_holds)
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
        // T10-196: not while dead, as in a co-op game, which closes the page on a death: the respawn and game-over prompts
        // are drawn over it ("Press fire to respawn") while the fire key does something else there.
        if !playing.session.vitals().is_alive() {
            return;
        }
        let lines = objective_lines(playing.session.gameplay(), self.hud.strings());
        let level = level_info(
            &playing.session,
            self.levels.shown_name(&playing.level_id).as_str(),
            self.levels.description_of(&playing.level_id),
            self.levels.par_seconds(&playing.level_id),
            self.hud.strings(),
        );
        self.hud.open_netricsa(lines, level);
        self.show_netricsa_buttons();
        // What was held (a walking key) must not stay held while the world stands.
        self.controls.release_all_but_triggers();
        self.drop_held_scope();
    }

    /// While the page is open over a co-op level, which goes on behind it (the others play on, the host's world runs), the
    /// page does not stay as it was when it opened (T10-196): the HUD's numbers behind it are read again each frame, and
    /// once a second the objectives and the statistics (kills, score, secrets, playing time) are put on it afresh, with
    /// the scroll places and the box that was chosen kept. What a guest's copy of the session does not know (it is the host
    /// that counts some of it) shows as the guest has it.
    pub(super) fn refresh_netricsa_in_co_op(&mut self) {
        if self.coop.is_none() || !self.netricsa_open() {
            return;
        }
        let Some(Phase::Playing(playing)) = &mut self.phase else {
            return;
        };
        let vertical = self.state.settings.vertical_weapons_list;
        playing.hud_state =
            super::hud_state_of(playing, self.levels.vfs(), None, vertical, &self.crosshair);
        if !self.hud.netricsa_refresh_due(REFRESH_SECONDS) {
            return;
        }
        let lines = objective_lines(playing.session.gameplay(), self.hud.strings());
        let level = level_info(
            &playing.session,
            self.levels.shown_name(&playing.level_id).as_str(),
            self.levels.description_of(&playing.level_id),
            self.levels.par_seconds(&playing.level_id),
            self.hud.strings(),
        );
        self.hud.refresh_netricsa(lines, level);
    }

    /// Give the open page the buttons of the device in use.
    pub(super) fn show_netricsa_buttons(&mut self) {
        if !self.netricsa_open() {
            return;
        }
        let pad = self.pad_in_use.then(|| pad_prompts(self.controls.keys()));
        self.hud.set_netricsa_pad(pad);
        self.hud.set_netricsa_finger(self.touch_prefs.enabled);
    }

    /// An input while the page is open: the display key, Escape, Start and the right mouse button close it, the arrows,
    /// the page keys, the wheel and the pad's D-pad and left stick scroll it; nothing reaches the game.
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
                    && (key.is_enter() || self.controls.is_bound(USE, Binding::Key(key)))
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
                    || (button == GamepadButton::East && east_closes(self.controls.keys()))
                {
                    self.hud.close_netricsa();
                } else if self.controls.is_bound(USE, Binding::GamepadButton(button)) {
                    self.hud.toggle_netricsa_left();
                } else {
                    self.step_dpad();
                    return;
                }
                // A direction that did something else does not go on scrolling.
                self.dpad_xy = (0.0, 0.0);
            }
            // T10-166: the mouse alone: the left button is the Use key, the right one goes back as in the menus.
            InputEvent::MouseButton {
                button,
                pressed: true,
            } => match button {
                // T10-211: the button that opened the page closes it, as a key does.
                _ if self
                    .controls
                    .is_bound(DISPLAY_NETRICSA, Binding::Mouse(button)) =>
                {
                    self.hud.close_netricsa();
                }
                MouseButton::Left => self.hud.toggle_netricsa_left(),
                MouseButton::Right | MouseButton::Back => self.hud.close_netricsa(),
                _ if self.controls.is_bound(USE, Binding::Mouse(button)) => {
                    self.hud.toggle_netricsa_left();
                }
                _ => {}
            },
            // The same for a trigger, which counts once for each pull.
            InputEvent::GamepadAxis {
                axis: axis @ (GamepadAxis::LeftTrigger | GamepadAxis::RightTrigger),
                ..
            } => {
                let was = self.controls.trigger_down(axis);
                self.controls.on_event(input);
                if was || !self.controls.trigger_down(axis) {
                    return;
                }
                let binding = Binding::GamepadAxis {
                    axis,
                    positive: true,
                };
                if self.controls.is_bound(DISPLAY_NETRICSA, binding) {
                    self.hud.close_netricsa();
                } else if self.controls.is_bound(USE, binding) {
                    self.hud.toggle_netricsa_left();
                }
            }
            InputEvent::Scroll { dy, .. } => {
                let lines = if dy > 0.0 {
                    -WHEEL_LINES
                } else if dy < 0.0 {
                    WHEEL_LINES
                } else {
                    0
                };
                // The wheel has no second axis: it scrolls the description while that is what the left box shows.
                if self.hud.netricsa_description() {
                    self.hud.scroll_netricsa_description(lines);
                } else {
                    self.hud.scroll_netricsa(lines);
                }
            }
            _ => {}
        }
    }

    /// A step of the pad's directions while the page is open, repeated while held: up and down scroll the objectives,
    /// left and right the description.
    pub(super) fn netricsa_step(&mut self, nav: NavInput) {
        match nav {
            NavInput::Up => self.hud.scroll_netricsa(-1),
            NavInput::Down => self.hud.scroll_netricsa(1),
            NavInput::Left => self.hud.scroll_netricsa_description(-WHEEL_LINES),
            NavInput::Right => self.hud.scroll_netricsa_description(WHEEL_LINES),
            _ => {}
        }
    }
}

/// Seconds between two refreshes of the open page in a co-op level.
const REFRESH_SECONDS: f32 = 1.0;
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
    fn the_level_is_silent_while_netricsa_or_the_console_holds_it() {
        use super::world_sound_heard;
        assert!(world_sound_heard(true, false, false, false));
        assert!(!world_sound_heard(true, true, false, false));
        assert!(!world_sound_heard(true, false, true, false));
        assert!(!world_sound_heard(false, false, false, false));
        // A co-op level: under the pause menu (not "playing") and under Netricsa's page.
        assert!(world_sound_heard(false, false, false, true));
        assert!(world_sound_heard(true, true, false, true));
    }

    use super::*;
    use crate::controls::pad_row_id;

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

    #[test]
    fn the_prompts_follow_the_bindings_and_close_is_b_otherwise() {
        let keys = KeyMap::standard();
        assert_eq!(
            pad_prompts(&keys),
            PadPrompts {
                exit: Some(PadPicture::B),
                toggle: Some(PadPicture::X),
            }
        );
        let bound = keys.with_rows(|id| {
            if id == pad_row_id(DISPLAY_NETRICSA) {
                Some("Pad Y".to_owned())
            } else if id == pad_row_id(USE) {
                Some("Pad B".to_owned())
            } else {
                None
            }
        });
        assert!(!east_closes(&bound), "B switches the box");
        assert_eq!(
            pad_prompts(&bound),
            PadPrompts {
                exit: Some(PadPicture::Y),
                toggle: Some(PadPicture::B),
            }
        );
    }
}
