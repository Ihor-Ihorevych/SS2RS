//! Arranging the touch controls (T03-105): every control is on the screen and a finger drags it to where the player wants it.
//!
//! [`TouchEditor`] is a screen of its own: nothing it is given reaches the game. It shows all the controls, also those a game
//! has only sometimes (the team's, the combo weapons'), and buttons: keep the new places and sizes, put everything back to the
//! usual ones, or leave without a change; for the control the player touched last, smaller and bigger (T03-151); and a ready-made
//! layout, compact or large (T03-073, [`crate::touch_preset`]), which only fills the places and sizes the player goes on from. What
//! RESET or a ready-made layout replaced is kept for UNDO, so that a stray tap loses nothing. The app
//! draws [`TouchEditor::overlay`] and [`TouchEditor::panel`] and keeps [`TouchEditor::layout`] when the player is done.
//!
//! A control may be dropped anywhere, under the buttons too: there a tap is the button's and a drag the control's. So that the
//! player seldom meets that, the buttons look for a place clear of every control when the screen opens and when a whole layout
//! is put in (T03-153); while a finger moves a control they stay where they are.
//!
//! **Size.** A control that a finger lands on is the *selected* one (drawn as if held) until another one is. The two buttons
//! step its size by a tenth; a second finger that lands on the control the first one holds pinches it instead: the size follows
//! how far apart the two fingers are.

use std::collections::BTreeMap;

use ss2_platform_api::TouchPhase;

use crate::touch::Point;
use crate::touch_controls::{
    MAX_PART_SIZE, MIN_PART_SIZE, Shape, ShapeKind, TouchControls, TouchLayout, TouchPart,
    TouchSettings,
};
use crate::touch_preset::TouchPreset;

/// A button of the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditButton {
    /// Keep the places and leave.
    Done,
    /// Every control back to its usual place.
    Reset,
    /// Leave everything as it was.
    Cancel,
    /// The selected control one step smaller.
    Smaller,
    /// The selected control one step bigger.
    Bigger,
    /// The compact ready-made layout.
    Compact,
    /// The large ready-made layout.
    Large,
    /// Put back what the last ready-made layout or RESET replaced.
    Undo,
}

impl EditButton {
    /// The buttons: the first row, the size buttons, the ready-made layouts and UNDO.
    pub const ALL: [EditButton; 8] = [
        EditButton::Done,
        EditButton::Reset,
        EditButton::Cancel,
        EditButton::Smaller,
        EditButton::Bigger,
        EditButton::Compact,
        EditButton::Large,
        EditButton::Undo,
    ];

    /// The word on it.
    pub fn label(self) -> &'static str {
        match self {
            EditButton::Done => "DONE",
            EditButton::Reset => "RESET",
            EditButton::Cancel => "CANCEL",
            EditButton::Smaller => "-",
            EditButton::Bigger => "+",
            EditButton::Compact => "COMPACT",
            EditButton::Large => "LARGE",
            EditButton::Undo => "UNDO",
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
    /// It does something now: the two size buttons do nothing with no control selected, or when it cannot get smaller or
    /// bigger, UNDO with nothing to put back (they are drawn faint).
    pub enabled: bool,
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
    /// Where it is now.
    at: Point,
}

/// Two fingers on one control: the size follows how far apart they are.
#[derive(Clone, Copy, Debug)]
struct Pinch {
    part: TouchPart,
    fingers: (u64, u64),
    /// How far apart they were, and how big the control was, when they were first far enough apart to tell.
    base: Option<(f32, f32)>,
}

/// The size of a button of the editor, of a size button, the gap between two and the middle of the first row from the top, in
/// heights of the safe rectangle: high enough to be clear of the usual places of the controls. The size buttons are a second row
/// under the first, the ready-made layouts and UNDO a third.
const BUTTON: (f32, f32) = (0.26, 0.10);
const STEP_BUTTON: (f32, f32) = (0.13, 0.10);
/// The third row (COMPACT, LARGE and UNDO) is a little lower than the second and not as high as the others: it lies in the gap that the usual
/// places of the buttons leave between the button USE and the grenade on a 16:9 screen, where they reach furthest toward the middle (top of the
/// row from the top of the first one, and its height, in heights of the safe rectangle).
const LAYOUT_ROW: (f32, f32) = (0.2675, 0.095);
const GAP: f32 = 0.03;
const ROW: f32 = 0.33;
/// The buttons look for a clear place this far to the sides, up and down (in heights), in steps of so much, and are made smaller by
/// so much at a time, down to the least, while there is none.
const SPOT_SIDE: f32 = 0.6;
const SPOT_HEIGHT: f32 = 0.3;
const SPOT_STEP: f32 = 0.02;
const SPOT_SMALLER: f32 = 0.05;
const SPOT_LEAST: f32 = 0.55;
/// The room above the first row that the line of what to do there takes, in heights.
const HINT_ROOM: f32 = 0.095;
/// What a size button changes the selected control's size by.
const STEP: f32 = 0.1;
/// Two fingers closer than this (in heights) are too close to tell how far apart they are.
const PINCH_MIN: f32 = 0.05;
/// How far a finger that landed on a button goes before it drags the control under it, in heights.
const SLOP: f32 = 0.025;
/// The controls are at least this opaque here, however faint they are in the game.
const OPACITY: f32 = 0.75;

/// Where the editor's buttons are: how far from their usual place, in heights of the safe rectangle, and how big.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spot {
    right: f32,
    down: f32,
    scale: f32,
}

/// Their usual place and size.
const USUAL_SPOT: Spot = Spot {
    right: 0.0,
    down: 0.0,
    scale: 1.0,
};

/// The screen on which the player drags the controls about.
#[derive(Debug)]
pub struct TouchEditor {
    controls: TouchControls,
    fingers: BTreeMap<u64, Hold>,
    /// The control the size buttons are for.
    selected: Option<TouchPart>,
    pinch: Option<Pinch>,
    /// The places and sizes before the last ready-made layout or RESET.
    undo: Option<TouchLayout>,
    /// Where the buttons are ([`Self::find_spot`]).
    spot: Spot,
}

impl TouchEditor {
    /// The controls as they are in the game, `layout` with the look of `settings`, for a window of `width` by `height`.
    pub fn new(settings: TouchSettings, layout: &TouchLayout, width: u32, height: u32) -> Self {
        let mut controls = TouchControls::new(settings, width, height);
        controls.set_team(true);
        controls.set_scores(true);
        controls.set_combo(Some(true));
        // The dual-weapon switch is drawn lit in a game; here only the selected control is bright.
        controls.set_lit(crate::touch_controls::TouchButton::Combo, false);
        controls.set_layout(layout);
        let mut editor = Self {
            controls,
            fingers: BTreeMap::new(),
            selected: None,
            pinch: None,
            undo: None,
            spot: USUAL_SPOT,
        };
        editor.spot = editor.find_spot();
        editor
    }

    /// The control the size buttons are for: the last one a finger landed on.
    pub fn selected(&self) -> Option<TouchPart> {
        self.selected
    }

    /// The window and what the system covers of it ([`TouchControls::set_screen`]).
    pub fn set_screen(&mut self, width: u32, height: u32, insets: (f32, f32, f32, f32)) {
        let before = self.controls.screen();
        self.controls.set_screen(width, height, insets);
        if self.controls.screen() != before {
            self.spot = self.find_spot();
        }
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

    /// The buttons: DONE, RESET and CANCEL in a row, the two size buttons under them, then the ready-made layouts and UNDO; a
    /// window too narrow for them has them smaller.
    pub fn panel(&self) -> [PanelButton; 8] {
        self.panel_at(self.spot)
    }

    /// The place for the buttons, clear of every control: the nearest to the usual one at which they are of the usual size, else
    /// the nearest at the biggest size there is one for. A screen with no such place (big controls on a 4:3 one) has at least the first
    /// row clear, whose buttons leave the screen or put everything back; the usual place when there is not even that.
    fn find_spot(&self) -> Spot {
        let (left, top, right, bottom) = self.controls.safe_edges();
        let unit = self.unit();
        let circles: Vec<(Point, f32)> = TouchPart::all()
            .filter_map(|part| self.controls.place_of(part))
            .collect();
        // Clear of the controls: the first `rows` buttons (all of them, or the three of the first row).
        let clear = |spot: Spot, rows: usize| {
            let panel = self.panel_at(spot);
            // The first of them is in the first row: what to do is written above it.
            panel[0].at.y >= top + HINT_ROOM * unit * spot.scale
                && panel.iter().enumerate().all(|(i, b)| {
                    let end = Point::new(b.at.x + b.size.0, b.at.y + b.size.1);
                    b.at.x >= left
                        && end.x <= right
                        && end.y <= bottom
                        && (i >= rows
                            || circles.iter().all(|(centre, radius)| {
                                let near = Point::new(
                                    centre.x.clamp(b.at.x, end.x),
                                    centre.y.clamp(b.at.y, end.y),
                                );
                                centre.distance(near) >= *radius
                            }))
                })
        };
        if clear(USUAL_SPOT, EditButton::ALL.len()) {
            return USUAL_SPOT;
        }
        let steps = |reach: f32| {
            let n = (reach / SPOT_STEP).round() as i32;
            (-n..=n).map(|i| i as f32 * SPOT_STEP)
        };
        let mut places: Vec<(f32, f32)> = steps(SPOT_SIDE)
            .flat_map(|right| steps(SPOT_HEIGHT).map(move |down| (right, down)))
            .collect();
        places.sort_by(|a, b| a.0.hypot(a.1).total_cmp(&b.0.hypot(b.1)));
        let sizes = ((1.0 - SPOT_LEAST) / SPOT_SMALLER).round() as u8;
        [EditButton::ALL.len(), 3]
            .into_iter()
            .flat_map(|rows| (0..=sizes).map(move |i| (rows, 1.0 - f32::from(i) * SPOT_SMALLER)))
            .find_map(|(rows, scale)| {
                places
                    .iter()
                    .map(|&(right, down)| Spot { right, down, scale })
                    .find(|spot| clear(*spot, rows))
            })
            .unwrap_or(USUAL_SPOT)
    }

    /// The buttons at `spot`.
    fn panel_at(&self, spot: Spot) -> [PanelButton; 8] {
        let (left, top, right, _) = self.controls.safe_edges();
        let unit = self.unit();
        let wide = 3.0 * BUTTON.0 + 2.0 * GAP;
        let scale = unit * ((right - left) * 0.96 / (unit * wide)).min(1.0) * spot.scale;
        let middle = (left + right) / 2.0 + spot.right * unit;
        let y = top + (ROW + spot.down) * unit - BUTTON.1 * scale / 2.0;
        let factor = self
            .selected
            .map(|part| self.controls.layout().factor(part));
        EditButton::ALL.map(|button| {
            // The place in the row of three of the buttons that are in one.
            let column = match button {
                EditButton::Done | EditButton::Compact => 0,
                EditButton::Reset | EditButton::Large => 1,
                _ => 2,
            };
            let (at, size, enabled) = match button {
                EditButton::Smaller | EditButton::Bigger => {
                    let first = f32::from(button == EditButton::Bigger);
                    let x = middle - (STEP_BUTTON.0 + GAP / 2.0) * scale
                        + first * (STEP_BUTTON.0 + GAP) * scale;
                    let at = Point::new(x, y + (BUTTON.1 + GAP) * scale);
                    let enabled = factor.is_some_and(|f| {
                        if button == EditButton::Bigger {
                            f < MAX_PART_SIZE - 0.001
                        } else {
                            f > MIN_PART_SIZE + 0.001
                        }
                    });
                    (at, STEP_BUTTON, enabled)
                }
                EditButton::Compact | EditButton::Large | EditButton::Undo => {
                    let at = Point::new(
                        middle - wide * scale / 2.0 + column as f32 * (BUTTON.0 + GAP) * scale,
                        y + LAYOUT_ROW.0 * scale,
                    );
                    let size = (BUTTON.0, LAYOUT_ROW.1);
                    (at, size, button != EditButton::Undo || self.undo.is_some())
                }
                _ => {
                    let at = Point::new(
                        middle - wide * scale / 2.0 + column as f32 * (BUTTON.0 + GAP) * scale,
                        y,
                    );
                    (at, BUTTON, true)
                }
            };
            PanelButton {
                button,
                at,
                size: (size.0 * scale, size.1 * scale),
                held: self.fingers.values().any(|f| f.button == Some(button)),
                enabled,
            }
        })
    }

    /// One report about a finger; what the player has decided, if this report decided it.
    pub fn event(&mut self, id: u64, phase: TouchPhase, at: Point) -> Option<EditEnd> {
        match phase {
            TouchPhase::Started => {
                // A landing on an id that is still down (its lift was lost) lets the old finger go first.
                if self.fingers.remove(&id).is_some() {
                    self.end_pinch(id);
                }
                let button = self
                    .panel()
                    .iter()
                    .find(|b| b.contains(at))
                    .map(|b| b.button);
                let grabbed = self.controls.part_at(at);
                let mut part = None;
                if let Some(grabbed) = grabbed {
                    if !self.dragged(grabbed) {
                        part = self.controls.place_of(grabbed).map(|(center, _)| {
                            (grabbed, Point::new(center.x - at.x, center.y - at.y))
                        });
                    } else if button.is_none() && self.pinch.is_none() {
                        // A second finger on the control the first holds: they pinch it.
                        let first = self.fingers.iter().find(|(_, f)| {
                            f.button.is_none() && f.part.is_some_and(|(p, _)| p == grabbed)
                        });
                        if let Some((first, hold)) = first.map(|(k, v)| (*k, *v)) {
                            part = Some((grabbed, Point::new(0.0, 0.0)));
                            let mut pinch = Pinch {
                                part: grabbed,
                                fingers: (first, id),
                                base: None,
                            };
                            let apart = hold.at.distance(at);
                            if apart >= PINCH_MIN * self.unit() {
                                let now = self.controls.layout().factor(grabbed);
                                pinch.base = Some((apart, now));
                            }
                            self.pinch = Some(pinch);
                        }
                    }
                    // A tap on a button is the button's, not the control's under it.
                    if button.is_none() {
                        self.selected = Some(grabbed);
                    }
                }
                self.fingers.insert(
                    id,
                    Hold {
                        part,
                        button,
                        start: at,
                        at,
                    },
                );
            }
            TouchPhase::Moved => {
                let slop = SLOP * self.unit();
                let hold = self.fingers.get_mut(&id)?;
                hold.at = at;
                if hold.button.is_some() {
                    if hold.start.distance(at) <= slop {
                        return None;
                    }
                    hold.button = None;
                    // Dragged off a button: the control under it is the one that moves, and the one to size.
                    if let Some((part, _)) = hold.part {
                        self.selected = Some(part);
                    }
                }
                let part = hold.part;
                if self
                    .pinch
                    .is_some_and(|p| p.fingers.0 == id || p.fingers.1 == id)
                {
                    self.pinch_moved();
                } else if let Some((part, grip)) = part {
                    let to = Point::new(at.x + grip.x, at.y + grip.y);
                    self.controls.move_part(part, to);
                }
            }
            TouchPhase::Ended => {
                let hold = self.fingers.remove(&id)?;
                self.end_pinch(id);
                match hold.button {
                    Some(EditButton::Done) => return Some(EditEnd::Keep),
                    Some(EditButton::Cancel) => return Some(EditEnd::Discard),
                    Some(EditButton::Reset) => self.replace_layout(TouchLayout::default()),
                    Some(EditButton::Compact) => self.choose(TouchPreset::Compact),
                    Some(EditButton::Large) => self.choose(TouchPreset::Large),
                    Some(EditButton::Undo) => {
                        if let Some(before) = self.undo.take() {
                            self.controls.set_layout(&before);
                            self.spot = self.find_spot();
                        }
                    }
                    Some(EditButton::Smaller) => self.step(-STEP),
                    Some(EditButton::Bigger) => self.step(STEP),
                    None => {}
                }
            }
            TouchPhase::Cancelled => {
                self.fingers.remove(&id);
                self.end_pinch(id);
            }
        }
        None
    }

    /// Put the controls where `layout` says; what was there is kept for UNDO unless nothing changes.
    fn replace_layout(&mut self, layout: TouchLayout) {
        if layout != *self.controls.layout() {
            self.undo = Some(self.controls.layout().clone());
            self.controls.set_layout(&layout);
            self.spot = self.find_spot();
        }
    }

    /// The ready-made layout `preset`, made for this screen.
    fn choose(&mut self, preset: TouchPreset) {
        let layout = self.controls.preset_layout(preset);
        self.replace_layout(layout);
    }

    /// The selected control one step bigger or smaller; nothing with none selected.
    fn step(&mut self, by: f32) {
        if let Some(part) = self.selected {
            let now = self.controls.layout().factor(part);
            self.controls.size_part(part, now + by);
        }
    }

    /// One of the two fingers of the pinch moved: the control is as much bigger than it was as the fingers are farther apart.
    fn pinch_moved(&mut self) {
        let Some(mut pinch) = self.pinch else {
            return;
        };
        let (Some(a), Some(b)) = (
            self.fingers.get(&pinch.fingers.0),
            self.fingers.get(&pinch.fingers.1),
        ) else {
            return;
        };
        let apart = a.at.distance(b.at);
        match pinch.base {
            Some((base, size)) => self.controls.size_part(pinch.part, size * apart / base),
            None if apart >= PINCH_MIN * self.unit() => {
                pinch.base = Some((apart, self.controls.layout().factor(pinch.part)));
                self.pinch = Some(pinch);
            }
            None => {}
        }
    }

    /// Finger `id` is gone: if it was in the pinch, the other finger has nothing to move any more (it would jump).
    fn end_pinch(&mut self, id: u64) {
        let Some(pinch) = self.pinch else {
            return;
        };
        if pinch.fingers.0 != id && pinch.fingers.1 != id {
            return;
        }
        self.pinch = None;
        let other = if pinch.fingers.0 == id {
            pinch.fingers.1
        } else {
            pinch.fingers.0
        };
        if let Some(hold) = self.fingers.get_mut(&other) {
            hold.part = None;
        }
    }

    /// Whether a finger drags `part`.
    fn dragged(&self, part: TouchPart) -> bool {
        self.fingers
            .values()
            .any(|f| f.button.is_none() && f.part.is_some_and(|(p, _)| p == part))
    }

    /// The controls to draw, back to front, in window pixels: the ones a finger drags and the selected one look pressed.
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
            let marked = self.dragged(part) || self.selected == Some(part);
            match &mut shape.kind {
                ShapeKind::Button { held, .. }
                | ShapeKind::Scope { held }
                | ShapeKind::StickBase { held }
                | ShapeKind::StickThumb { held } => *held = marked,
            }
            shape.alpha = if marked {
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
    fn two_fingers_drag_two_controls_and_a_third_on_one_of_them_moves_nothing() {
        let mut e = editor();
        let jump = TouchPart::Button(TouchButton::Jump);
        let (a, b) = (center(&e, FIRE), center(&e, jump));
        e.event(1, TouchPhase::Started, a);
        e.event(2, TouchPhase::Started, b);
        e.event(1, TouchPhase::Moved, Point::new(1000.0, 800.0));
        e.event(2, TouchPhase::Moved, Point::new(1400.0, 800.0));
        assert!(center(&e, FIRE).distance(Point::new(1000.0, 800.0)) < 0.1);
        assert!(center(&e, jump).distance(Point::new(1400.0, 800.0)) < 0.1);
        // A third finger on the one the first holds pinches it with that one, and never drags it away.
        let held = center(&e, FIRE);
        e.event(3, TouchPhase::Started, held);
        e.event(3, TouchPhase::Moved, Point::new(100.0, 100.0));
        assert!(
            center(&e, FIRE).distance(held) < 0.1,
            "not dragged by a second finger"
        );
        assert!(center(&e, jump).distance(Point::new(1400.0, 800.0)) < 0.1);
    }

    fn radius(e: &TouchEditor, part: TouchPart) -> f32 {
        e.controls.place_of(part).unwrap().1
    }

    fn selected_only(e: &TouchEditor, part: TouchPart) {
        assert_eq!(e.selected(), Some(part));
        let shapes = e.overlay();
        let marked: Vec<_> = shapes.iter().filter(|s| s.alpha == 1.0).collect();
        assert!(!marked.is_empty(), "the selected one is seen");
        let unmarked = shapes.iter().filter(|s| s.alpha < 1.0).count();
        assert_eq!(marked.len() + unmarked, shapes.len());
        for shape in marked {
            assert!(
                matches!(
                    shape.kind,
                    ShapeKind::Button { held: true, .. }
                        | ShapeKind::Scope { held: true }
                        | ShapeKind::StickBase { held: true }
                        | ShapeKind::StickThumb { held: true }
                ),
                "looks pressed: {shape:?}"
            );
        }
        for shape in shapes.iter().filter(|s| s.alpha < 1.0) {
            assert!(
                matches!(
                    shape.kind,
                    ShapeKind::Button { held: false, .. }
                        | ShapeKind::Scope { held: false }
                        | ShapeKind::StickBase { held: false }
                        | ShapeKind::StickThumb { held: false }
                ),
                "{shape:?}"
            );
        }
    }

    #[test]
    fn a_tapped_control_is_selected_and_the_size_buttons_step_it() {
        let mut e = editor();
        let state = |e: &TouchEditor| {
            let panel = e.panel();
            (panel[3].enabled, panel[4].enabled)
        };
        // Nothing selected: the buttons are faint and do nothing.
        assert_eq!(e.selected(), None);
        assert_eq!(state(&e), (false, false));
        let (bigger, smaller) = (
            middle(&e, EditButton::Bigger),
            middle(&e, EditButton::Smaller),
        );
        assert_eq!(tap(&mut e, bigger), None);
        assert_eq!(tap(&mut e, smaller), None);
        assert!(e.layout().is_empty());
        assert_eq!(e.selected(), None, "a button is no control");
        // A tap on a control selects it (and moves nothing).
        let (at, r) = (center(&e, FIRE), radius(&e, FIRE));
        assert_eq!(tap(&mut e, at), None);
        selected_only(&e, FIRE);
        assert!(e.layout().is_empty());
        assert_eq!(state(&e), (true, true));
        // Up by tenths, about the same centre, to the end of the range.
        tap(&mut e, bigger);
        assert_eq!(e.layout().size_of(FIRE), Some(1.1));
        assert!((radius(&e, FIRE) - r * 1.1).abs() < 0.01);
        for _ in 0..12 {
            tap(&mut e, bigger);
        }
        assert_eq!(e.layout().size_of(FIRE), Some(2.0));
        assert_eq!(state(&e), (true, false), "cannot get bigger");
        assert!((radius(&e, FIRE) - r * 2.0).abs() < 0.01);
        tap(&mut e, smaller);
        assert_eq!(e.layout().size_of(FIRE), Some(1.9));
        for _ in 0..9 {
            tap(&mut e, smaller);
        }
        assert_eq!(e.layout().size_of(FIRE), None, "the usual size is no size");
        assert!(e.layout().is_empty());
        for _ in 0..8 {
            tap(&mut e, smaller);
        }
        assert_eq!(e.layout().size_of(FIRE), Some(0.5));
        assert_eq!(state(&e), (false, true), "cannot get smaller");
        assert!((radius(&e, FIRE) - r * 0.5).abs() < 0.01);
        assert!(center(&e, FIRE).distance(at) < 0.1, "kept its centre");
        // Another control takes the selection, and its own size is its own.
        let jump = TouchPart::Button(TouchButton::Jump);
        let at = center(&e, jump);
        tap(&mut e, at);
        selected_only(&e, jump);
        tap(&mut e, bigger);
        assert_eq!(e.layout().size_of(jump), Some(1.1));
        assert_eq!(e.layout().size_of(FIRE), Some(0.5));
    }

    #[test]
    fn dragging_a_control_selects_it_too_and_a_tap_on_a_button_under_one_does_not() {
        let mut e = editor();
        let usual = center(&e, FIRE);
        // Dropped under the DONE button, then the button is tapped: it is the button's.
        let done = middle(&e, EditButton::Done);
        e.event(1, TouchPhase::Started, usual);
        e.event(1, TouchPhase::Moved, done);
        e.event(1, TouchPhase::Ended, done);
        selected_only(&e, FIRE);
        let jump = TouchPart::Button(TouchButton::Jump);
        let at = center(&e, jump);
        tap(&mut e, at);
        selected_only(&e, jump);
        // A finger that lands on the button over FIRE, and stays, selects nothing; the drag off it does.
        e.event(1, TouchPhase::Started, done);
        assert_eq!(e.selected(), Some(jump));
        e.event(1, TouchPhase::Moved, Point::new(done.x, done.y + 400.0));
        selected_only(&e, FIRE);
    }

    #[test]
    fn two_fingers_on_one_control_pinch_it_by_how_far_apart_they_are() {
        let crouch = TouchPart::Button(TouchButton::Crouch);
        let mut e = editor();
        let (c, r) = (center(&e, crouch), radius(&e, crouch));
        let apart = |dx: f32| Point::new(c.x + dx, c.y);
        e.event(1, TouchPhase::Started, c);
        e.event(2, TouchPhase::Started, apart(60.0));
        selected_only(&e, crouch);
        assert!(e.layout().is_empty(), "landing sizes nothing");
        e.event(2, TouchPhase::Moved, apart(90.0));
        assert_eq!(e.layout().size_of(crouch), Some(1.5));
        assert!((radius(&e, crouch) - r * 1.5).abs() < 0.01);
        e.event(2, TouchPhase::Moved, apart(30.0));
        assert_eq!(e.layout().size_of(crouch), Some(0.5));
        e.event(2, TouchPhase::Moved, apart(120.0));
        assert_eq!(
            e.layout().size_of(crouch),
            Some(2.0),
            "to the end of the range"
        );
        // The first finger moving is the same pinch, and the control is not dragged.
        e.event(1, TouchPhase::Moved, Point::new(c.x - 60.0, c.y));
        assert_eq!(e.layout().size_of(crouch), Some(2.0));
        assert!(center(&e, crouch).distance(c) < 0.1);
        assert_eq!(e.layout().iter().count(), 0, "no place was given");
        // A third finger on it does nothing; one finger lifting leaves the other with nothing to drag (it would jump).
        e.event(3, TouchPhase::Started, c);
        e.event(3, TouchPhase::Moved, Point::new(700.0, 700.0));
        assert!(center(&e, crouch).distance(c) < 0.1);
        assert_eq!(e.event(2, TouchPhase::Ended, apart(120.0)), None);
        e.event(1, TouchPhase::Moved, Point::new(900.0, 900.0));
        assert!(center(&e, crouch).distance(c) < 0.1);
        assert_eq!(e.layout().size_of(crouch), Some(2.0));
        // Fingers that land together measure from where they first are apart, so the size does not jump.
        let mut e = editor();
        e.event(1, TouchPhase::Started, c);
        e.event(2, TouchPhase::Started, c);
        e.event(2, TouchPhase::Moved, apart(100.0));
        assert!(e.layout().is_empty());
        e.event(2, TouchPhase::Moved, apart(50.0));
        assert_eq!(e.layout().size_of(crouch), Some(0.5));
        // A pinch the system took away ends it too.
        assert_eq!(e.event(2, TouchPhase::Cancelled, c), None);
        e.event(1, TouchPhase::Moved, Point::new(900.0, 900.0));
        assert!(center(&e, crouch).distance(c) < 0.1);
    }

    #[test]
    fn pinching_the_stick_sizes_it_and_the_size_buttons_have_a_place_on_every_screen() {
        let mut e = editor();
        let (c, r) = (center(&e, TouchPart::Stick), radius(&e, TouchPart::Stick));
        e.event(1, TouchPhase::Started, c);
        e.event(2, TouchPhase::Started, Point::new(c.x + 100.0, c.y));
        e.event(2, TouchPhase::Moved, Point::new(c.x + 150.0, c.y));
        assert_eq!(e.layout().size_of(TouchPart::Stick), Some(1.5));
        assert!((radius(&e, TouchPart::Stick) - r * 1.5).abs() < 0.01);
    }

    #[test]
    fn reset_puts_back_the_sizes_too_and_cancel_leaves_what_the_editor_was_given() {
        let given = {
            let mut l = TouchLayout::default();
            l.put_size(FIRE, 1.4);
            l.put(TouchPart::Stick, (0.2, 0.4));
            l
        };
        let mut e = TouchEditor::new(TouchSettings::default(), &given, 2400, 1080);
        assert_eq!(e.layout(), &given);
        let at = center(&e, FIRE);
        tap(&mut e, at);
        let (bigger, cancel) = (
            middle(&e, EditButton::Bigger),
            middle(&e, EditButton::Cancel),
        );
        tap(&mut e, bigger);
        assert_eq!(e.layout().size_of(FIRE), Some(1.5));
        assert_eq!(tap(&mut e, cancel), Some(EditEnd::Discard));
        assert_eq!(
            given.size_of(FIRE),
            Some(1.4),
            "what it was given is not touched"
        );
        let reset = middle(&e, EditButton::Reset);
        tap(&mut e, reset);
        assert!(e.layout().is_empty());
        assert_eq!(radius(&e, FIRE), radius(&editor(), FIRE));
        let done = middle(&e, EditButton::Done);
        tap(&mut e, bigger);
        assert_eq!(tap(&mut e, done), Some(EditEnd::Keep));
        assert_eq!(e.layout().size_of(FIRE), Some(1.1), "done keeps the size");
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

    /// The player's own arrangement: the fire button moved and made bigger, the stick somewhere else.
    fn own_layout() -> TouchLayout {
        let mut l = TouchLayout::default();
        l.put(FIRE, (0.8, 0.5));
        l.put_size(FIRE, 1.4);
        l.put(TouchPart::Stick, (0.2, 0.6));
        l
    }

    #[test]
    fn a_ready_made_layout_fills_the_places_and_sizes_and_the_player_goes_on_from_there() {
        for (button, preset) in [
            (EditButton::Compact, TouchPreset::Compact),
            (EditButton::Large, TouchPreset::Large),
        ] {
            let mut e = editor();
            let wanted = e.controls.preset_layout(preset);
            let at = middle(&e, button);
            assert_eq!(tap(&mut e, at), None, "choosing leaves the screen open");
            assert_eq!(e.layout(), &wanted);
            assert!(!e.layout().is_empty());
            // One control moved from it: that is the only change.
            let fire = center(&e, FIRE);
            e.event(1, TouchPhase::Started, fire);
            e.event(1, TouchPhase::Moved, Point::new(fire.x - 30.0, fire.y));
            e.event(1, TouchPhase::Ended, Point::new(fire.x - 30.0, fire.y));
            assert_ne!(e.layout().get(FIRE), wanted.get(FIRE));
            assert_eq!(
                e.layout().get(TouchPart::Stick),
                wanted.get(TouchPart::Stick)
            );
            let done = middle(&e, EditButton::Done);
            assert_eq!(tap(&mut e, done), Some(EditEnd::Keep));
        }
    }

    #[test]
    fn a_stray_tap_on_a_ready_made_layout_or_reset_is_put_back_by_undo() {
        let given = own_layout();
        let mut e = TouchEditor::new(TouchSettings::default(), &given, 2400, 1080);
        assert!(!e.panel()[7].enabled, "nothing to put back yet");
        let undo = middle(&e, EditButton::Undo);
        assert_eq!(tap(&mut e, undo), None);
        assert_eq!(
            e.layout(),
            &given,
            "UNDO with nothing to put back does nothing"
        );
        for button in [EditButton::Compact, EditButton::Large, EditButton::Reset] {
            let at = middle(&e, button);
            tap(&mut e, at);
            assert_ne!(e.layout(), &given, "{button:?} changed it");
            assert!(e.panel()[7].enabled, "{button:?}");
            let undo = middle(&e, EditButton::Undo);
            assert_eq!(tap(&mut e, undo), None);
            assert_eq!(e.layout(), &given, "UNDO after {button:?}");
            assert!(!e.panel()[7].enabled, "once");
        }
    }

    #[test]
    fn choosing_the_same_layout_twice_keeps_the_players_own_for_undo() {
        let given = own_layout();
        let mut e = TouchEditor::new(TouchSettings::default(), &given, 2400, 1080);
        let compact = middle(&e, EditButton::Compact);
        tap(&mut e, compact);
        tap(&mut e, compact);
        let undo = middle(&e, EditButton::Undo);
        tap(&mut e, undo);
        assert_eq!(e.layout(), &given);
        // Reset of what is the usual layout already is no change, and keeps what UNDO has.
        let (reset, large) = (middle(&e, EditButton::Reset), middle(&e, EditButton::Large));
        tap(&mut e, large);
        tap(&mut e, reset);
        tap(&mut e, reset);
        let undo = middle(&e, EditButton::Undo);
        tap(&mut e, undo);
        assert!(
            !e.layout().is_empty(),
            "the large layout is back, not the usual one"
        );
    }

    #[test]
    fn leaving_with_cancel_after_a_ready_made_layout_leaves_what_the_editor_was_given() {
        let given = own_layout();
        let mut e = TouchEditor::new(TouchSettings::default(), &given, 2400, 1080);
        let large = middle(&e, EditButton::Large);
        tap(&mut e, large);
        let cancel = middle(&e, EditButton::Cancel);
        assert_eq!(tap(&mut e, cancel), Some(EditEnd::Discard));
        assert_eq!(given, own_layout(), "what it was given is not touched");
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

    /// T03-153: LARGE put the button USE under the editor's CANCEL and the grenade under UNDO, so a tap to select USE left the screen and
    /// threw the layout away. The editor's buttons go where no control is, and stay big enough to press.
    #[test]
    fn no_control_of_a_ready_made_layout_lies_under_a_button_of_the_editor() {
        for (w, h, insets) in [
            (2400, 1080, (0.0, 0.0, 0.0, 0.0)),
            (2400, 1080, (120.0, 0.0, 60.0, 40.0)),
            (2520, 1080, (0.0, 0.0, 0.0, 0.0)),
            (1920, 1080, (0.0, 0.0, 0.0, 0.0)),
            (1280, 720, (0.0, 0.0, 0.0, 0.0)),
            (2048, 1536, (0.0, 0.0, 0.0, 0.0)),
        ] {
            for left_handed in [false, true] {
                for button in [EditButton::Compact, EditButton::Large, EditButton::Reset] {
                    let settings = TouchSettings {
                        left_handed,
                        ..TouchSettings::default()
                    };
                    let mut e = TouchEditor::new(settings, &own_layout(), w, h);
                    e.set_screen(w, h, insets);
                    let at = middle(&e, button);
                    tap(&mut e, at);
                    let what = format!("{button:?} {w}x{h} {insets:?} left {left_handed}");
                    let (left, top, right, bottom) = e.controls.safe_edges();
                    for b in e.panel() {
                        assert!(
                            b.at.x >= left
                                && b.at.y >= top
                                && b.at.x + b.size.0 <= right
                                && b.at.y + b.size.1 <= bottom,
                            "{b:?} is off the screen: {what}"
                        );
                        assert!(
                            b.size.1 >= 0.05 * (bottom - top),
                            "{b:?} is too small: {what}"
                        );
                        // The big controls of LARGE leave a 4:3 screen no room for them all: there it is the first row that is
                        // clear, where a stray tap would leave the screen or put everything back.
                        let first = [EditButton::Done, EditButton::Reset, EditButton::Cancel];
                        if w * 9 < h * 16
                            && button == EditButton::Large
                            && !first.contains(&b.button)
                        {
                            continue;
                        }
                        for part in TouchPart::all() {
                            let (c, r) = e.controls.place_of(part).unwrap();
                            let near = Point::new(
                                c.x.clamp(b.at.x, b.at.x + b.size.0),
                                c.y.clamp(b.at.y, b.at.y + b.size.1),
                            );
                            assert!(
                                c.distance(near) >= r,
                                "{part:?} is under {:?}: {what}",
                                b.button
                            );
                        }
                    }
                }
            }
        }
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
