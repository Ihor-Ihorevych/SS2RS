//! The screen on which the player arranges the touch controls (T03-105): the Controls page's "MOVE AND RESIZE BUTTONS" opens it, over
//! the main menu's options and over those of a paused game alike.
//!
//! What a finger does there is `ss2_platform::touch_edit`'s; here it gets the fingers (and the mouse as one), is drawn over the
//! paused game's HUD, so that the player sees what a button would hide, and its result (places and sizes, T03-151) goes into
//! `touch.toml`. Enter and the pad's A keep them, Escape (Android's Back) and the pad's B leave them as they were.

use ss2_platform::system_ui::SafeInsets;
use ss2_platform::touch::Point;
use ss2_platform::touch_edit::{EditButton, EditEnd, TouchEditor};
use ss2_platform_api::{
    GamepadButton, InputEvent, KeyCode, MouseButton, PlatformEvent, TouchPhase,
};
use ss2_ui::hud::HudState;

use super::{App, Phase, Scene};

/// The finger the mouse is here.
const MOUSE: u64 = u64::MAX;

impl App {
    /// Open the screen on the controls as they are.
    pub(super) fn open_touch_editor(&mut self) {
        let (width, height) = self.window.as_ref().map_or((1280, 720), |w| w.size());
        self.mouse_finger_down = false;
        self.touch_editor = Some(TouchEditor::new(
            self.touch_prefs.settings,
            &self.touch_prefs.layout,
            width,
            height,
        ));
    }

    /// Close it, keeping the places if the player said so.
    fn close_touch_editor(&mut self, end: EditEnd) {
        let Some(editor) = self.touch_editor.take() else {
            return;
        };
        if end == EditEnd::Keep && *editor.layout() != self.touch_prefs.layout {
            self.touch_prefs.layout = editor.layout().clone();
            self.save_touch_prefs();
        }
    }

    /// One event while the screen is open: every input is its own. `false` for what is no input (a resize, a lost focus).
    pub(super) fn touch_editor_event(&mut self, event: &PlatformEvent) -> bool {
        let PlatformEvent::Input(input) = event else {
            return false;
        };
        let finger = match *input {
            InputEvent::Touch { id, phase, x, y } => Some((id, phase, Point::new(x, y))),
            InputEvent::CursorMoved { x, y } => {
                self.cursor = ss2_ui::Vec2 { x, y };
                self.mouse_finger_down
                    .then_some((MOUSE, TouchPhase::Moved, Point::new(x, y)))
            }
            InputEvent::MouseButton {
                button: MouseButton::Left,
                pressed,
            } => {
                self.mouse_finger_down = pressed;
                let phase = if pressed {
                    TouchPhase::Started
                } else {
                    TouchPhase::Ended
                };
                Some((MOUSE, phase, Point::new(self.cursor.x, self.cursor.y)))
            }
            _ => None,
        };
        let end = match (finger, input) {
            (Some((id, phase, at)), _) => self
                .touch_editor
                .as_mut()
                .and_then(|editor| editor.event(id, phase, at)),
            (
                None,
                InputEvent::Key {
                    key: KeyCode::Enter | KeyCode::NumpadEnter,
                    pressed: true,
                    repeat: false,
                }
                | InputEvent::GamepadButton {
                    button: GamepadButton::South,
                    pressed: true,
                    ..
                },
            ) => Some(EditEnd::Keep),
            (
                None,
                InputEvent::Key {
                    key: KeyCode::Escape,
                    pressed: true,
                    repeat: false,
                }
                | InputEvent::GamepadButton {
                    button: GamepadButton::East,
                    pressed: true,
                    ..
                },
            ) => Some(EditEnd::Discard),
            _ => None,
        };
        if let Some(end) = end {
            self.close_touch_editor(end);
        }
        true
    }

    /// Draw the screen, if it is open, into the HUD's frame: the paused game's HUD, the controls, the buttons. Whether it did. The
    /// screen closes by itself when what it was opened from is gone (a co-op host has left, say).
    pub(super) fn draw_touch_editor(&mut self, window: (u32, u32), insets: SafeInsets) -> bool {
        let Some(editor) = self.touch_editor.as_mut() else {
            return false;
        };
        if self.state.scene != Scene::Menu
            || !self.menu.shows_options_panel()
            || self.wizard.is_some()
            || self.movie.is_some()
        {
            self.touch_editor = None;
            return false;
        }
        editor.set_screen(
            window.0,
            window.1,
            (insets.left, insets.top, insets.right, insets.bottom),
        );
        let (shapes, panel) = (editor.overlay(), editor.panel());
        let hint =
            ss2_ui::own_text::say(self.hud.strings(), crate::touch_overlay::EDIT_HINT).into_owned();
        let nothing = HudState::default();
        let state = match &self.phase {
            Some(Phase::Playing(playing)) => &playing.hud_state,
            _ => &nothing,
        };
        self.hud
            .build(self.renderer.as_mut(), self.levels.vfs(), window, state);
        if let Some(renderer) = self.renderer.as_mut() {
            self.touch_art.prepare(renderer, &shapes);
        }
        let art = &self.touch_art;
        let image_of = |image| art.handle(image);
        crate::touch_overlay::fill(&shapes, &image_of, &mut self.touch_frame);
        let words = EditButton::ALL.map(|b| crate::touch_overlay::edit_word(self.hud.strings(), b));
        let word = |button: EditButton| {
            let at = EditButton::ALL.iter().position(|b| *b == button);
            at.map_or_else(|| button.label().into(), |i| words[i].clone())
        };
        crate::touch_overlay::edit_panel(&panel, &hint, &word, &mut self.touch_frame);
        self.hud.add_overlay(&self.touch_frame, window, &image_of);
        true
    }
}
