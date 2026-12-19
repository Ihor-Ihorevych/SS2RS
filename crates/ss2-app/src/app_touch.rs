//! Touch in the app (T03-004): a finger on a menu is a mouse.
//!
//! The window loop reports every finger as [`InputEvent::Touch`]. Out of a level (the menus, the level list, the
//! statistics, a movie, the pause menu) the **first** finger down is the mouse: landing presses the left button where it
//! landed, moving drags (a slider follows the finger), lifting releases (a tap on a row or a button is a click). A second
//! finger is ignored while the first is down. In a level the fingers are the touch controls' (T03-009): the stick, the
//! look pad and the buttons of `ss2_platform::touch_controls`, whose answers are turned into the events a gamepad and a
//! mouse would have sent (the stick is a left stick, looking is mouse motion, a button is the key the player has bound to
//! its action), so that everything downstream (sensitivity, weapon switching, Netricsa, pause) is the code that serves them.
//!
//! The controls are on for Android, or on a PC with `SS2_TOUCH=1` (or `enabled = true` in `touch.toml`); then the **mouse
//! stands in for a finger** in a level: the left button is a finger down, the cursor moves it, so the controls can be tried
//! with a mouse (the cursor is not captured then).

use ss2_platform::touch::{FingerEvent, Point};
use ss2_platform_api::{
    AppControl, AppHandler, InputEvent, MouseButton, PlatformEvent, TouchPhase,
};

use super::App;

/// The mouse events a finger report comes to: the cursor goes where the finger is, and the left button follows its
/// landing and lifting. Pure, so that the sequence of a drag can be tested without an app.
pub(crate) fn mouse_for(event: &FingerEvent<()>) -> Vec<InputEvent> {
    let at = |p: &Point| InputEvent::CursorMoved { x: p.x, y: p.y };
    let button = |pressed| InputEvent::MouseButton {
        button: MouseButton::Left,
        pressed,
    };
    match event {
        FingerEvent::Down { at: p, .. } => vec![at(p), button(true)],
        FingerEvent::Moved { at: p, .. } => vec![at(p)],
        FingerEvent::Up { at: p, .. } => vec![at(p), button(false)],
        FingerEvent::Cancelled { .. } => vec![button(false)],
    }
}

impl App {
    /// One finger report. Returns what the app answers to the loop.
    pub(super) fn touch_event(&mut self, id: u64, phase: TouchPhase, x: f32, y: f32) -> AppControl {
        if self.is_playing() {
            return if self.touch_prefs.enabled {
                self.touch_play(id, phase, x, y)
            } else {
                self.control()
            };
        }
        self.touch_menus(id, phase, x, y)
    }

    /// One finger report in the menus (or anywhere that is not a level in play): the first finger is the mouse.
    fn touch_menus(&mut self, id: u64, phase: TouchPhase, x: f32, y: f32) -> AppControl {
        // The controls' fingers do not follow into a menu: let go of what they held.
        if self.touch_controls.as_ref().is_some_and(|c| c.is_busy()) && self.release_play_touch() == AppControl::Exit {
            return AppControl::Exit;
        }
        let now = self.clock.as_secs_f32();
        // Only the first finger is the mouse; a second one lands on nobody.
        let free = self.touch_menu.is_empty();
        let events = self
            .touch_menu
            .event_all(id, phase, Point::new(x, y), now, |_| free.then_some(()));
        for event in &events {
            for mouse in mouse_for(event) {
                if self.event(PlatformEvent::Input(mouse)) == AppControl::Exit {
                    return AppControl::Exit;
                }
            }
        }
        self.control()
    }

    /// One finger report in a level: the touch controls take it, and what they answer is fed in as the events of a pad and
    /// a mouse.
    fn touch_play(&mut self, id: u64, phase: TouchPhase, x: f32, y: f32) -> AppControl {
        // A finger that came from a menu is not the controls'.
        if !self.touch_menu.is_empty() {
            self.release_touch();
        }
        let window = self.window.as_ref().map(|w| (w.size(), w.safe_insets()));
        let Some(((width, height), insets)) = window else {
            return self.control();
        };
        let now = self.clock.as_secs_f32();
        let mode = if self.netricsa_open() {
            TouchMode::NetricsaOpen
        } else {
            TouchMode::Play
        };
        let settings = self.touch_prefs.settings;
        let controls = self
            .touch_controls
            .get_or_insert_with(|| TouchControls::new(settings, width, height));
        controls.set_screen(width, height, (insets.left, insets.top, insets.right, insets.bottom));
        controls.set_mode(mode);
        controls.event(id, phase, Point::new(x, y), now);
        self.feed_touch_outputs()
    }

    /// Feed what the touch controls have asked as the events of a pad, a mouse and the keys.
    fn feed_touch_outputs(&mut self) -> AppControl {
        let outputs = match &mut self.touch_controls {
            Some(controls) => controls.take_outputs(),
            None => return self.control(),
        };
        let mut events = Vec::new();
        {
            let keys = self.controls.keys();
            let bound = |action: &str| {
                keys.bindings(action)
                    .iter()
                    .copied()
                    .find(|b| !matches!(b, Binding::GamepadAxis { .. }))
            };
            for output in &outputs {
                events.extend(events_for(output, &bound));
            }
        }
        // What is fed in is the app's own: the mouse stand-in must not take the fire button's click for a finger.
        let was_synthetic = std::mem::replace(&mut self.touch_synthetic, true);
        let mut answer = self.control();
        for event in events {
            if self.event(PlatformEvent::Input(event)) == AppControl::Exit {
                answer = AppControl::Exit;
                break;
            }
        }
        self.touch_synthetic = was_synthetic;
        answer
    }

    /// Let go of everything the touch controls hold, as events (a menu opened, the focus left).
    pub(super) fn release_play_touch(&mut self) -> AppControl {
        if let Some(controls) = &mut self.touch_controls {
            controls.release_all();
        }
        self.feed_touch_outputs()
    }

    /// With the touch controls on and a level in play the mouse is a finger: a click is a landing, the cursor moves it, and
    /// the raw motion (which would also turn the view) is dropped. `true` when the event was taken.
    pub(super) fn mouse_as_finger(&mut self, event: &PlatformEvent) -> bool {
        if !self.touch_prefs.enabled || self.touch_synthetic || !self.is_playing() {
            return false;
        }
        let PlatformEvent::Input(input) = event else {
            return false;
        };
        match *input {
            InputEvent::MouseMotion { .. } => true,
            InputEvent::CursorMoved { x, y } => {
                self.cursor = ss2_ui::Vec2 { x, y };
                if self.mouse_finger_down {
                    self.touch_play(MOUSE_FINGER, TouchPhase::Moved, x, y);
                }
                true
            }
            InputEvent::MouseButton {
                button: MouseButton::Left,
                pressed,
            } => {
                let (x, y) = (self.cursor.x, self.cursor.y);
                self.mouse_finger_down = pressed;
                let phase = if pressed {
                    TouchPhase::Started
                } else {
                    TouchPhase::Ended
                };
                self.touch_play(MOUSE_FINGER, phase, x, y);
                true
            }
            _ => false,
        }
    }

    /// Let go of every finger that stands for the mouse (the app lost the focus, a level began).
    pub(super) fn release_touch(&mut self) {
        for event in self.touch_menu.cancel_all() {
            for mouse in mouse_for(&event) {
                self.event(PlatformEvent::Input(mouse));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_platform::touch::TouchTracker;

    fn feed(
        t: &mut TouchTracker<()>,
        id: u64,
        phase: TouchPhase,
        x: f32,
        y: f32,
    ) -> Vec<InputEvent> {
        let free = t.is_empty();
        t.event_all(id, phase, Point::new(x, y), 0.0, |_| free.then_some(()))
            .iter()
            .flat_map(mouse_for)
            .collect()
    }

    fn moved(x: f32, y: f32) -> InputEvent {
        InputEvent::CursorMoved { x, y }
    }

    fn left(pressed: bool) -> InputEvent {
        InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed,
        }
    }

    #[test]
    fn a_drag_of_one_finger_is_a_press_a_run_of_moves_and_a_release() {
        let mut t = TouchTracker::default();
        assert_eq!(
            feed(&mut t, 1, TouchPhase::Started, 100.0, 50.0),
            vec![moved(100.0, 50.0), left(true)]
        );
        assert_eq!(
            feed(&mut t, 1, TouchPhase::Moved, 140.0, 50.0),
            vec![moved(140.0, 50.0)]
        );
        assert_eq!(
            feed(&mut t, 1, TouchPhase::Ended, 180.0, 50.0),
            vec![moved(180.0, 50.0), left(false)]
        );
    }

    #[test]
    fn a_second_finger_is_not_a_second_mouse() {
        let mut t = TouchTracker::default();
        feed(&mut t, 1, TouchPhase::Started, 100.0, 50.0);
        assert!(feed(&mut t, 2, TouchPhase::Started, 400.0, 300.0).is_empty());
        assert!(feed(&mut t, 2, TouchPhase::Moved, 410.0, 300.0).is_empty());
        assert!(feed(&mut t, 2, TouchPhase::Ended, 410.0, 300.0).is_empty());
        // The first finger carries on as if nothing happened, and a new one can land once it is up.
        assert_eq!(
            feed(&mut t, 1, TouchPhase::Ended, 100.0, 50.0),
            vec![moved(100.0, 50.0), left(false)]
        );
        assert_eq!(
            feed(&mut t, 3, TouchPhase::Started, 7.0, 8.0),
            vec![moved(7.0, 8.0), left(true)]
        );
    }

    #[test]
    fn a_finger_the_system_takes_away_lets_go_of_the_button() {
        let mut t = TouchTracker::default();
        feed(&mut t, 1, TouchPhase::Started, 100.0, 50.0);
        assert_eq!(
            feed(&mut t, 1, TouchPhase::Cancelled, 0.0, 0.0),
            vec![left(false)]
        );
    }
}
