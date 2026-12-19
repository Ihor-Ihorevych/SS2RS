//! Touch in the app (T03-004): a finger on a menu is a mouse.
//!
//! The window loop reports every finger as [`InputEvent::Touch`]. Out of a level (the menus, the level list, the
//! statistics, a movie, the pause menu) the **first** finger down is the mouse: landing presses the left button where it
//! landed, moving drags (a slider follows the finger), lifting releases (a tap on a row or a button is a click). A second
//! finger is ignored while the first is down. In a level the fingers are the touch controls' (T03-009), and
//! until those exist they are ignored.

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
        // In a level the touch controls own the fingers; none exist yet.
        if self.is_playing() {
            return self.control();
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
