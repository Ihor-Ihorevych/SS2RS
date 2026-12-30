//! The keyboard on the screen (T10-153): with the touch controls on, or a name edited with a gamepad (T10-012b), a text field gets
//! [`ss2_ui::touch_keyboard::TouchKeyboard`] while it takes text: the co-op address, a player's, a profile's and a save's name,
//! the data folder and the chat. What it types goes in as the events of a real keyboard, so the fields know nothing of it.
//!
//! With the pad: the D-pad and the stick move the focus, A types the key, B drops the text as Esc does, X deletes, Y is
//! Shift and Start finishes. The sticks, the triggers and the shoulder buttons go on playing while the chat is typed in.

use ss2_core::input::NavInput;
use ss2_platform_api::{
    AppHandler, GamepadButton, InputEvent, KeyCode, MouseButton, PlatformEvent, TouchPhase,
};
use ss2_ui::touch_keyboard::Typed;
use ss2_ui::{DrawList, Rect, UiInput, Vec2};

use super::App;
use crate::wizard_scene::WizardScene;
use ss2_ui::slot_screen::SlotScreen;

/// The finger the mouse is on the keyboard.
const MOUSE: u64 = u64::MAX;

/// The most of the clipboard one paste takes, characters: a field takes far less, and a clipboard may hold a book.
const PASTE_CHARS: usize = 400;

/// The keyboard events a typed key comes to. (A paste is the clipboard's text, which only the app can read: none here.)
pub(crate) fn key_events(typed: Typed) -> Vec<InputEvent> {
    let key = match typed {
        Typed::Char(c) => return vec![InputEvent::Text(c.to_string())],
        Typed::Paste => return Vec::new(),
        Typed::Backspace => KeyCode::Backspace,
        Typed::Enter => KeyCode::Enter,
        Typed::Close => KeyCode::Escape,
    };
    [true, false]
        .map(|pressed| InputEvent::Key {
            key,
            pressed,
            repeat: false,
        })
        .to_vec()
}

impl App {
    /// Whether the keyboard is on the screen.
    pub(super) fn keyboard_up(&self) -> bool {
        self.keyboard_screen().is_some()
    }

    /// The screen in canvas units while the keyboard is up.
    fn keyboard_screen(&self) -> Option<Rect> {
        let fingers = self.touch_prefs.enabled && (self.naming_a_field() || self.chatting());
        if !fingers && !self.pad_typing() {
            return None;
        }
        let (w, h) = self.window.as_ref()?.size();
        Some(crate::window_metrics(w, h)?.clear_area())
    }

    /// Whether a menu's text field takes text.
    fn naming_a_field(&self) -> bool {
        self.wizard.as_ref().is_some_and(WizardScene::typing)
            || self.slots.as_ref().is_some_and(SlotScreen::naming)
            || self.profile_naming()
            || self.coop_typing()
            || self.menu.options_typing()
    }

    /// Whether the chat's line takes text.
    fn chatting(&self) -> bool {
        self.is_playing() && self.coop.is_some() && self.chat.is_open()
    }

    /// Whether the chat is typed with a gamepad (T10-166).
    pub(super) fn pad_chatting(&self) -> bool {
        self.pad_in_use && self.chatting()
    }

    /// Whether a text field is edited with a gamepad.
    fn pad_typing(&self) -> bool {
        self.pad_in_use && (self.naming_a_field() || self.chatting())
    }

    /// A menu input while the pad types: it works the keyboard and the screen behind hears nothing. `true` when it did.
    pub(super) fn keyboard_nav(&mut self, input: UiInput) -> bool {
        let UiInput::Nav(nav) = input else {
            return false;
        };
        if !self.pad_typing() {
            return false;
        }
        match nav {
            NavInput::Activate => {
                if let Some(typed) = self.keyboard.press_focus() {
                    self.type_on(typed);
                }
            }
            NavInput::Back => self.type_on(Typed::Close),
            _ => self.keyboard.move_focus(nav),
        }
        true
    }

    /// The pad's buttons the menus have no input for, or another one: `true` when the keyboard took it.
    pub(super) fn keyboard_pad(&mut self, event: &PlatformEvent) -> bool {
        let PlatformEvent::Input(InputEvent::GamepadButton {
            button,
            pressed: true,
            ..
        }) = event
        else {
            return false;
        };
        if !self.pad_typing() {
            return false;
        }
        // In the menus these come by way of the menu's own inputs.
        let chatting = self.chatting();
        match button {
            GamepadButton::DPadUp
            | GamepadButton::DPadDown
            | GamepadButton::DPadLeft
            | GamepadButton::DPadRight
                if chatting =>
            {
                self.step_dpad();
            }
            GamepadButton::South if chatting => {
                self.keyboard_nav(UiInput::Nav(NavInput::Activate));
            }
            GamepadButton::East if chatting => self.type_on(Typed::Close),
            GamepadButton::West => self.type_on(Typed::Backspace),
            GamepadButton::North => self.keyboard.toggle_shift(),
            GamepadButton::Start => self.type_on(Typed::Enter),
            _ => return false,
        }
        true
    }

    /// One finger report: `true` when it is the keyboard's.
    pub(super) fn keyboard_finger(&mut self, id: u64, phase: TouchPhase, x: f32, y: f32) -> bool {
        if self.keyboard.owns(id) {
            if let Some(canvas) = self.canvas().filter(|_| phase != TouchPhase::Cancelled) {
                self.keyboard.slide(id, canvas.to_canvas(Vec2 { x, y }));
            }
            let form = match phase {
                TouchPhase::Ended | TouchPhase::Cancelled => self.keyboard.release(id),
                _ => None,
            };
            // T10-200: another form of the letter takes its place.
            if let Some(form) = form.filter(|_| phase == TouchPhase::Ended) {
                self.type_on(Typed::Backspace);
                self.type_on(Typed::Char(form));
            }
            return true;
        }
        if phase != TouchPhase::Started {
            return false;
        }
        let (Some(screen), Some(canvas)) = (self.keyboard_screen(), self.canvas()) else {
            return false;
        };
        let at = canvas.to_canvas(Vec2 { x, y });
        let Some(typed) = self.keyboard.press(id, at, screen) else {
            return false;
        };
        if let Some(typed) = typed {
            self.type_on(typed);
        }
        true
    }

    /// The mouse is a finger to the keyboard: `true` when its button was the keyboard's.
    pub(super) fn keyboard_mouse(&mut self, event: &PlatformEvent) -> bool {
        let PlatformEvent::Input(InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed,
        }) = event
        else {
            return false;
        };
        let phase = if *pressed {
            TouchPhase::Started
        } else {
            TouchPhase::Ended
        };
        self.keyboard_finger(MOUSE, phase, self.cursor.x, self.cursor.y)
    }

    /// What a paste key types (T03-146): the clipboard's text as typed text, which the field filters as it does any; the same
    /// read as the co-op address's paste button.
    fn pasted(&mut self) -> Vec<InputEvent> {
        let text: String = (self.wizard_keys.clipboard_text().unwrap_or_default())
            .chars()
            .take(PASTE_CHARS)
            .collect();
        if text.is_empty() {
            Vec::new()
        } else {
            vec![InputEvent::Text(text)]
        }
    }

    fn type_on(&mut self, typed: Typed) {
        // These keys are the keyboard's own: they do not say the player put the pad down.
        let was = std::mem::replace(&mut self.typing_on_screen, true);
        let events = if typed == Typed::Paste {
            self.pasted()
        } else {
            key_events(typed)
        };
        for event in events {
            self.event(PlatformEvent::Input(event));
        }
        self.typing_on_screen = was;
    }

    /// Once a frame: a held Backspace goes on.
    pub(super) fn keyboard_tick(&mut self, dt: f32) {
        let up = self.keyboard_screen().is_some();
        // T03-146: a server's address and a port are Latin; a name and a chat line may be in Russian.
        let latin =
            (self.coop_screen.as_ref()).is_some_and(ss2_ui::coop_menu::CoopMenu::typing_latin_only);
        self.keyboard.set_latin_only(latin);
        if !up {
            self.keyboard.reset();
        } else if self.pad_typing() {
            self.keyboard.show_focus();
        } else {
            self.keyboard.hide_focus();
        }
        for _ in 0..self.keyboard.tick(dt) {
            if up {
                self.type_on(Typed::Backspace);
            }
        }
    }

    /// The keyboard over `under`, what else lies over the picture.
    pub(super) fn with_keyboard(&self, under: Option<DrawList>) -> Option<DrawList> {
        let Some(screen) = self.keyboard_screen() else {
            return under;
        };
        let mut list = under.unwrap_or_default();
        self.keyboard.draw(screen, &mut list);
        Some(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_are_text_and_the_rest_are_keys_that_go_down_and_up() {
        assert_eq!(
            key_events(Typed::Char('x')),
            [InputEvent::Text("x".to_owned())]
        );
        let key = |pressed| InputEvent::Key {
            key: KeyCode::Escape,
            pressed,
            repeat: false,
        };
        assert_eq!(key_events(Typed::Close), [key(true), key(false)]);
    }
}
