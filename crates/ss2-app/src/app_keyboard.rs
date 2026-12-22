//! The keyboard on the screen (T10-153): with the touch controls on, every text field gets
//! [`ss2_ui::touch_keyboard::TouchKeyboard`] while it takes text: the co-op address, a player's, a profile's and a save's name,
//! the data folder and the chat. What it types goes in as the events of a real keyboard, so the fields know nothing of it.

use ss2_platform_api::{AppHandler, InputEvent, KeyCode, MouseButton, PlatformEvent, TouchPhase};
use ss2_ui::scale::ScreenMetrics;
use ss2_ui::touch_keyboard::Typed;
use ss2_ui::{DrawList, Rect, Vec2};

use super::App;
use crate::wizard_scene::WizardScene;
use ss2_ui::slot_screen::SlotScreen;

/// The finger the mouse is on the keyboard.
const MOUSE: u64 = u64::MAX;

/// The keyboard events a typed key comes to.
pub(crate) fn key_events(typed: Typed) -> Vec<InputEvent> {
    let key = match typed {
        Typed::Char(c) => return vec![InputEvent::Text(c.to_string())],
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
    /// The screen in canvas units while the keyboard is up.
    fn keyboard_screen(&self) -> Option<Rect> {
        let typing = self.wizard.as_ref().is_some_and(WizardScene::typing)
            || self.slots.as_ref().is_some_and(SlotScreen::naming)
            || self.profile_naming()
            || self.coop_typing()
            || self.menu.options_typing()
            || (self.is_playing() && self.coop.is_some() && self.chat.is_open());
        if !typing || !self.touch_prefs.enabled {
            return None;
        }
        let (w, h) = self.window.as_ref()?.size();
        Some(ScreenMetrics::for_window(w, h)?.visible_area())
    }

    /// One finger report: `true` when it is the keyboard's.
    pub(super) fn keyboard_finger(&mut self, id: u64, phase: TouchPhase, x: f32, y: f32) -> bool {
        if self.keyboard.owns(id) {
            if matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled) {
                self.keyboard.release(id);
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

    fn type_on(&mut self, typed: Typed) {
        for event in key_events(typed) {
            self.event(PlatformEvent::Input(event));
        }
    }

    /// Once a frame: a held Backspace goes on.
    pub(super) fn keyboard_tick(&mut self, dt: f32) {
        let up = self.keyboard_screen().is_some();
        if !up {
            self.keyboard.reset();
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
