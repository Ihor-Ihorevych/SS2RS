//! The device in the player's hands (T10-166): the pad, or the keyboard and mouse. The button bar, the hints and the
//! prompts name the buttons of the one used last, and change with the first press on the other. While a pad is in use the
//! mouse pointer is hidden, and a mouse that is merely nudged neither brings it back nor moves the focus: it has to be
//! moved a little way, pressed or scrolled.
//!
//! The pad's directions become the steps of a menu here too, for everything that is stepped through: the menus, Netricsa's
//! page, the keyboard on the screen and the demo viewer.

use ss2_core::input::NavInput;
use ss2_platform_api::{GamepadAxis, GamepadButton, GamepadId, InputEvent, TouchPhase};
use ss2_ui::side_actions::Side;
use ss2_ui::{UiInput, Vec2};

use super::{App, Phase, Scene};
use crate::play_input::device_of;

/// How far, in window pixels, the mouse is moved before it takes over from a pad in the menus.
const MOUSE_TAKES_OVER: f32 = 8.0;

impl App {
    /// Follow which device `input` comes from. `true` when that is all there is to it: a nudged mouse, a pad that went.
    /// (The finger that brings the touch controls back is a landing like any other, T03-144: it shows them and goes on to
    /// be what it landed on. T03-111 dropped it, so a thumb put down for the stick did nothing until it lifted and landed
    /// again.)
    pub(super) fn follow_device(&mut self, input: &InputEvent) -> bool {
        if let InputEvent::GamepadDisconnected(pad) = *input {
            self.pad_gone(pad);
            return true;
        }
        // What the keyboard on the screen types and what the fingers' controls send is the app's own.
        if self.typing_on_screen || self.touch_synthetic {
            return false;
        }
        if let InputEvent::CursorMoved { x, y } = *input
            && self.pad_in_use
            && !self.is_playing()
        {
            let at = Vec2 { x, y };
            let rest = self.pointer_rest.get().unwrap_or(at);
            self.pointer_rest.set(Some(rest));
            if (at.x - rest.x).hypot(at.y - rest.y) < MOUSE_TAKES_OVER {
                self.cursor = at;
                return true;
            }
            self.set_pad_in_use(false);
            return false;
        }
        if let InputEvent::Touch {
            phase: TouchPhase::Started,
            ..
        } = *input
            && self.pad_in_use
            && self.touch_prefs.enabled
            && self.is_playing()
            && !self.entering()
        {
            self.set_pad_in_use(false);
            return false;
        }
        match (device_of(input), input) {
            (
                Some(true),
                InputEvent::GamepadButton { pad, .. } | InputEvent::GamepadAxis { pad, .. },
            ) => {
                self.pad_id = Some(*pad);
                ss2_ui::pad_words::set_playstation(
                    ss2_platform::gamepad::last_pad_make()
                        == ss2_platform::gamepad::PadMake::PlayStation,
                );
                self.set_pad_in_use(true);
            }
            (Some(false), _) => self.set_pad_in_use(false),
            _ => {}
        }
        false
    }

    fn set_pad_in_use(&mut self, pad: bool) {
        if self.pad_in_use != pad {
            self.pad_in_use = pad;
            self.pointer_rest.set(None);
            #[cfg(test)]
            self.pointer_shown.set(!pad);
            if let Some(window) = &self.window {
                window.set_cursor_shown(!pad);
            }
        }
        self.show_netricsa_buttons();
    }

    /// A pad was pulled out or its battery went. Another one than the player's says nothing; his own lets go of all it
    /// held, and a level in play waits behind the pause menu, which every device works.
    fn pad_gone(&mut self, pad: GamepadId) {
        if self.pad_id.is_some_and(|mine| mine != pad) {
            return;
        }
        self.pad_id = None;
        self.controls
            .on_event(&InputEvent::GamepadDisconnected(pad));
        (self.dpad_xy, self.stick_xy) = ((0.0, 0.0), (0.0, 0.0));
        if self.pad_in_use {
            self.set_pad_in_use(false);
            self.pause_if_playing();
        }
    }

    /// Follow the D-pad and the sticks, whatever has the screen, so that a direction let go in play or under a movie does
    /// not stay held for the next menu (T10-005b, T09-855), and a stick held through a menu still moves the player after it.
    pub(super) fn follow_directions(&mut self, input: &InputEvent) {
        match *input {
            InputEvent::GamepadButton {
                button, pressed, ..
            } => {
                let held = if pressed { 1.0 } else { 0.0 };
                match button {
                    GamepadButton::DPadUp => self.dpad_xy.1 = held,
                    GamepadButton::DPadDown => self.dpad_xy.1 = -held,
                    GamepadButton::DPadLeft => self.dpad_xy.0 = -held,
                    GamepadButton::DPadRight => self.dpad_xy.0 = held,
                    _ => {}
                }
            }
            InputEvent::GamepadAxis { axis, value, .. } => match axis {
                GamepadAxis::LeftStickX => self.stick_xy.0 = value,
                GamepadAxis::LeftStickY => self.stick_xy.1 = value,
                _ => {}
            },
            _ => {}
        }
        self.controls.follow_stick(input);
    }

    /// Whether the D-pad steps through what has the screen.
    fn takes_steps(&self) -> bool {
        self.movie.is_none() && (!self.is_playing() || self.netricsa_open() || self.pad_chatting())
    }

    fn clock_ms(&self) -> u64 {
        u64::try_from(self.clock.as_millis()).unwrap_or(u64::MAX)
    }

    /// The D-pad went down or up: its step is taken with the press, so that a tap between two frames counts.
    pub(super) fn step_dpad(&mut self) {
        let now = self.clock_ms();
        if let Some(nav) = self.dpad.update(self.dpad_xy.0, self.dpad_xy.1, now) {
            self.step(nav);
        }
    }

    /// Once a frame: the steps of a pushed stick and the repeats of a held direction.
    pub(super) fn step_held_directions(&mut self) {
        let now = self.clock_ms();
        // Play, a movie and a demo use the stick to move or not at all: a menu that opens over it waits for the stick to
        // come back to the middle once.
        let neutral = self.stick_xy.0.abs().max(self.stick_xy.1.abs()) < super::STICK_NEUTRAL;
        let elsewhere = self.is_playing() && !self.netricsa_open()
            || self.movie.is_some()
            || self.demo.is_some();
        if elsewhere {
            self.stick_armed = false;
        } else if neutral {
            self.stick_armed = true;
        }
        if !elsewhere
            && let Some(nav) = self.stick.update(self.stick_xy.0, self.stick_xy.1, now)
            && self.stick_armed
        {
            self.step(nav);
        }
        // T10-005b: a held D-pad direction steps the menu, then repeats as the stick does. One pressed where nothing is
        // stepped through is not held for the menu that comes next.
        if !self.takes_steps() {
            self.dpad_xy = (0.0, 0.0);
        }
        self.step_dpad();
    }

    /// One step of a direction, for what has the screen.
    fn step(&mut self, nav: NavInput) {
        if self.demo.is_some() {
            self.demo_step(nav);
        } else if self.is_playing() && self.netricsa_open() {
            self.netricsa_step(nav);
        } else {
            self.dispatch(UiInput::Nav(nav));
        }
    }

    /// The pad's X or Y in the menus: the side action the button bar shows for it.
    pub(super) fn side_button(&mut self, side: Side) {
        if self.movie.is_some()
            || self.demo.is_some()
            || self.wizard.is_some()
            || self.level_end.is_some()
        {
            return;
        }
        if let Some(screen) = &mut self.coop_screen {
            screen.side(side);
        } else if let Some(screen) = &mut self.profile_screen {
            screen.side(side);
        } else if self.slots.is_none() && self.setup.is_none() && self.state.scene == Scene::Menu {
            let commands = self.menu.side(side);
            self.run_menu_commands(commands);
        }
    }

    /// Tell the screens which device their hints are for.
    pub(super) fn show_device(&mut self) {
        // The lines under the level list and the settings say what the bar shows (T10-191).
        let pad = self.menu_view.set_pad(self.pad_in_use);
        if let Some(Phase::Picking(picker)) = &mut self.phase {
            picker.set_pad(pad);
        }
        if let Some(setup) = &mut self.setup {
            setup.screen.set_pad(pad);
        }
    }
}
