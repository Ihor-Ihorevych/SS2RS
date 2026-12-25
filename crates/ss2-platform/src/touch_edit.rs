//! Arranging the touch controls (T03-105): every control is on the screen and a finger drags it to where the player wants it.
//!
//! [`TouchEditor`] is a screen of its own: nothing it is given reaches the game. It shows all the controls, also those a game
//! has only sometimes (the team's, the combo weapons'), and three buttons: keep the new places, put everything back to the
//! usual ones, or leave without a change. The app draws [`TouchEditor::overlay`] and [`TouchEditor::panel`] and keeps
//! [`TouchEditor::layout`] when the player is done.
//!
//! A control may be dropped anywhere, under the three buttons too: there a tap is the button's and a drag the control's.

use std::collections::BTreeMap;

use ss2_platform_api::TouchPhase;

use crate::touch::Point;
use crate::touch_controls::{
    Shape, ShapeKind, TouchControls, TouchLayout, TouchPart, TouchSettings,
};

/// A button of the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditButton {
    /// Keep the places and leave.
    Done,
    /// Every control back to its usual place.
    Reset,
    /// Leave everything as it was.
    Cancel,
}

impl EditButton {
    /// The buttons from left to right.
    pub const ALL: [EditButton; 3] = [EditButton::Done, EditButton::Reset, EditButton::Cancel];

    /// The word on it.
    pub fn label(self) -> &'static str {
        match self {
            EditButton::Done => "DONE",
            EditButton::Reset => "RESET",
            EditButton::Cancel => "CANCEL",
        }
    }
}

/// How the player left the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditEnd {
    /// The new places are to be kept.
    Keep,
    /// They are not.
    Discard,
}

/// A button of the editor on the screen, in window pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelButton {
    /// Which.
    pub button: EditButton,
    /// Its left upper corner.
    pub at: Point,
    /// Its width and height.
    pub size: (f32, f32),
    /// A finger is on it.
    pub held: bool,
}

impl PanelButton {
    fn contains(&self, p: Point) -> bool {
        (self.at.x..=self.at.x + self.size.0).contains(&p.x)
            && (self.at.y..=self.at.y + self.size.1).contains(&p.y)
    }
}

/// A finger that is down.
#[derive(Clone, Copy, Debug)]
struct Hold {
    /// The control it took hold of, and that one's centre from the finger.
    part: Option<(TouchPart, Point)>,
    /// The button it landed on, until it has moved away.
    button: Option<EditButton>,
    start: Point,
}

/// The size of a button of the editor, the gap between two and the middle of their row from the top, in heights of the safe
/// rectangle: high enough to be clear of the usual places of the controls.
const BUTTON: (f32, f32) = (0.26, 0.10);
const GAP: f32 = 0.03;
const ROW: f32 = 0.33;
/// How far a finger that landed on a button goes before it drags the control under it, in heights.
const SLOP: f32 = 0.025;
/// The controls are at least this opaque here, however faint they are in the game.
const OPACITY: f32 = 0.75;

/// The screen on which the player drags the controls about.
#[derive(Debug)]
pub struct TouchEditor {
    controls: TouchControls,
    fingers: BTreeMap<u64, Hold>,
}

impl TouchEditor {
    /// The controls as they are in the game, `layout` with the look of `settings`, for a window of `width` by `height`.
    pub fn new(settings: TouchSettings, layout: &TouchLayout, width: u32, height: u32) -> Self {
        let mut controls = TouchControls::new(settings, width, height);
        controls.set_team(true);
        controls.set_combo(Some(true));
        controls.set_layout(layout);
        Self {
            controls,
            fingers: BTreeMap::new(),
        }
    }

    /// The window and what the system covers of it ([`TouchControls::set_screen`]).
    pub fn set_screen(&mut self, width: u32, height: u32, insets: (f32, f32, f32, f32)) {
        self.controls.set_screen(width, height, insets);
    }

    /// Where the controls are now.
    pub fn layout(&self) -> &TouchLayout {
        self.controls.layout()
    }

    /// The height of the safe rectangle in window pixels.
    fn unit(&self) -> f32 {
        let (_, top, _, bottom) = self.controls.safe_edges();
        bottom - top
    }

    /// The three buttons; a window too narrow for them has them smaller.
    pub fn panel(&self) -> [PanelButton; 3] {
        let (left, top, right, _) = self.controls.safe_edges();
        let unit = self.unit();
        let wide = 3.0 * BUTTON.0 + 2.0 * GAP;
        let scale = unit * ((right - left) * 0.96 / (unit * wide)).min(1.0);
        let x = (left + right - wide * scale) / 2.0;
        let y = top + ROW * unit - BUTTON.1 * scale / 2.0;
        let mut i = 0.0;
        EditButton::ALL.map(|button| {
            let at = Point::new(x + i * (BUTTON.0 + GAP) * scale, y);
            i += 1.0;
            PanelButton {
                button,
                at,
                size: (BUTTON.0 * scale, BUTTON.1 * scale),
                held: self.fingers.values().any(|f| f.button == Some(button)),
            }
        })
    }

    /// One report about a finger; what the player has decided, if this report decided it.
    pub fn event(&mut self, id: u64, phase: TouchPhase, at: Point) -> Option<EditEnd> {
        match phase {
            TouchPhase::Started => {
                let part = self
                    .controls
                    .part_at(at)
                    .filter(|part| !self.dragged(*part))
                    .and_then(|part| {
                        let (center, _) = self.controls.place_of(part)?;
                        Some((part, Point::new(center.x - at.x, center.y - at.y)))
                    });
                let button = self
                    .panel()
                    .iter()
                    .find(|b| b.contains(at))
                    .map(|b| b.button);
                self.fingers.insert(
                    id,
                    Hold {
                        part,
                        button,
                        start: at,
                    },
                );
            }
            TouchPhase::Moved => {
                let slop = SLOP * self.unit();
                let hold = self.fingers.get_mut(&id)?;
                if hold.button.is_some() {
                    if hold.start.distance(at) <= slop {
                        return None;
                    }
                    hold.button = None;
                }
                if let Some((part, grip)) = hold.part {
                    let to = Point::new(at.x + grip.x, at.y + grip.y);
                    self.controls.move_part(part, to);
                }
            }
            TouchPhase::Ended => match self.fingers.remove(&id)?.button {
                Some(EditButton::Done) => return Some(EditEnd::Keep),
                Some(EditButton::Cancel) => return Some(EditEnd::Discard),
                Some(EditButton::Reset) => self.controls.set_layout(&TouchLayout::default()),
                None => {}
            },
            TouchPhase::Cancelled => {
                self.fingers.remove(&id);
            }
        }
        None
    }

    /// Whether a finger drags `part`.
    fn dragged(&self, part: TouchPart) -> bool {
        self.fingers
            .values()
            .any(|f| f.button.is_none() && f.part.is_some_and(|(p, _)| p == part))
    }

    /// The controls to draw, back to front, in window pixels: the ones a finger drags look pressed.
    pub fn overlay(&self) -> Vec<Shape> {
        let mut shapes = self.controls.overlay();
        for shape in &mut shapes {
            let part = match shape.kind {
                ShapeKind::Button { button, .. } => TouchPart::Button(button),
                ShapeKind::Scope { .. } => {
                    TouchPart::Button(crate::touch_controls::TouchButton::AltFire)
                }
                ShapeKind::StickBase { .. } | ShapeKind::StickThumb { .. } => TouchPart::Stick,
            };
            let dragged = self.dragged(part);
            match &mut shape.kind {
                ShapeKind::Button { held, .. }
                | ShapeKind::Scope { held }
                | ShapeKind::StickBase { held }
                | ShapeKind::StickThumb { held } => *held = dragged,
            }
            shape.alpha = if dragged {
                1.0
            } else {
                shape.alpha.max(OPACITY)
            };
        }
        shapes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::touch_controls::TouchButton;

    const FIRE: TouchPart = TouchPart::Button(TouchButton::Fire);

    fn editor() -> TouchEditor {
        TouchEditor::new(
            TouchSettings::default(),
            &TouchLayout::default(),
            2400,
            1080,
        )
    }

    fn center(e: &TouchEditor, part: TouchPart) -> Point {
        e.controls.place_of(part).unwrap().0
    }

    fn middle(e: &TouchEditor, button: EditButton) -> Point {
        let b = e.panel().into_iter().find(|b| b.button == button).unwrap();
        Point::new(b.at.x + b.size.0 / 2.0, b.at.y + b.size.1 / 2.0)
    }

    fn tap(e: &mut TouchEditor, at: Point) -> Option<EditEnd> {
        assert_eq!(e.event(9, TouchPhase::Started, at), None);
        e.event(9, TouchPhase::Ended, at)
    }

    #[test]
    fn every_control_can_be_taken_hold_of_and_follows_its_finger() {
        for part in TouchPart::all() {
            let mut e = editor();
            let at = center(&e, part);
            // Off its middle: it does not jump under the finger.
            let grip = Point::new(at.x + 10.0, at.y - 5.0);
            e.event(1, TouchPhase::Started, grip);
            assert_eq!(center(&e, part), at, "landing moves nothing");
            e.event(1, TouchPhase::Moved, Point::new(1210.0, 595.0));
            let now = center(&e, part);
            assert!(
                now.distance(Point::new(1200.0, 600.0)) < 0.1,
                "{part:?}: {now:?}"
            );
            assert!(
                e.overlay().iter().any(|s| s.alpha == 1.0),
                "{part:?} is seen to be held"
            );
            assert_eq!(
                e.event(1, TouchPhase::Ended, Point::new(1210.0, 595.0)),
                None
            );
            assert!(center(&e, part).distance(Point::new(1200.0, 600.0)) < 0.1);
            assert_eq!(e.layout().iter().count(), 1, "only this one");
        }
    }

    #[test]
    fn two_fingers_drag_two_controls_and_never_the_same_one() {
        let mut e = editor();
        let jump = TouchPart::Button(TouchButton::Jump);
        let (a, b) = (center(&e, FIRE), center(&e, jump));
        e.event(1, TouchPhase::Started, a);
        e.event(2, TouchPhase::Started, b);
        e.event(3, TouchPhase::Started, a);
        e.event(3, TouchPhase::Moved, Point::new(100.0, 100.0));
        assert_eq!(center(&e, FIRE), a, "the first finger's");
        e.event(1, TouchPhase::Moved, Point::new(1000.0, 800.0));
        e.event(2, TouchPhase::Moved, Point::new(1400.0, 800.0));
        assert!(center(&e, FIRE).distance(Point::new(1000.0, 800.0)) < 0.1);
        assert!(center(&e, jump).distance(Point::new(1400.0, 800.0)) < 0.1);
    }

    #[test]
    fn done_keeps_cancel_does_not_and_reset_puts_all_back() {
        let mut e = editor();
        let usual = center(&e, FIRE);
        e.event(1, TouchPhase::Started, usual);
        e.event(1, TouchPhase::Moved, Point::new(1200.0, 700.0));
        e.event(1, TouchPhase::Ended, Point::new(1200.0, 700.0));
        assert!(!e.layout().is_empty());
        let at = middle(&e, EditButton::Done);
        assert_eq!(tap(&mut e, at), Some(EditEnd::Keep));
        let at = middle(&e, EditButton::Cancel);
        assert_eq!(tap(&mut e, at), Some(EditEnd::Discard));
        let at = middle(&e, EditButton::Reset);
        assert_eq!(tap(&mut e, at), None);
        assert!(e.layout().is_empty());
        assert_eq!(center(&e, FIRE), usual);
        // A finger that slides off a button, or is taken away by the system, presses nothing.
        let at = middle(&e, EditButton::Done);
        e.event(1, TouchPhase::Started, at);
        assert!(e.panel()[0].held);
        e.event(1, TouchPhase::Moved, Point::new(at.x, at.y + 300.0));
        assert_eq!(e.event(1, TouchPhase::Ended, at), None);
        e.event(1, TouchPhase::Started, at);
        assert_eq!(e.event(1, TouchPhase::Cancelled, at), None);
        assert!(!e.panel()[0].held);
    }

    #[test]
    fn a_control_under_a_button_is_dragged_away_and_a_tap_there_is_the_buttons() {
        let mut e = editor();
        let at = middle(&e, EditButton::Done);
        let usual = center(&e, FIRE);
        e.event(1, TouchPhase::Started, usual);
        e.event(1, TouchPhase::Moved, at);
        e.event(1, TouchPhase::Ended, at);
        assert_eq!(tap(&mut e, at), Some(EditEnd::Keep));
        e.event(1, TouchPhase::Started, at);
        e.event(1, TouchPhase::Moved, Point::new(at.x, 800.0));
        assert_eq!(e.event(1, TouchPhase::Ended, Point::new(at.x, 800.0)), None);
        assert!((center(&e, FIRE).y - 800.0).abs() < 0.1);
    }

    #[test]
    fn the_buttons_are_on_every_screen_and_clear_of_the_usual_places_on_a_wide_one() {
        for (w, h) in [
            (2400, 1080),
            (1920, 1080),
            (1600, 1200),
            (1080, 2400),
            (300, 300),
        ] {
            let e = TouchEditor::new(TouchSettings::default(), &TouchLayout::default(), w, h);
            for b in e.panel() {
                assert!(
                    b.at.x >= 0.0
                        && b.at.y >= 0.0
                        && b.at.x + b.size.0 <= w as f32
                        && b.at.y + b.size.1 <= h as f32,
                    "{b:?} on {w}x{h}"
                );
                if w * 9 >= h * 16 {
                    for part in TouchPart::all() {
                        let (c, r) = e.controls.place_of(part).unwrap();
                        let near = Point::new(
                            c.x.clamp(b.at.x, b.at.x + b.size.0),
                            c.y.clamp(b.at.y, b.at.y + b.size.1),
                        );
                        assert!(c.distance(near) >= r, "{part:?} on {w}x{h}");
                    }
                }
            }
        }
    }
}
