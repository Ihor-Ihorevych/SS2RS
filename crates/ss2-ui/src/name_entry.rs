//! The "Enter name" popup of the save list (T10-093): a text field with the name on offer, typing and
//! Backspace, Enter to accept and Esc to cancel, as the original's text popup answers (the typed text, or
//! nothing at all).
//!
//! As the original does, an empty field is not a name: accepting it takes the name that was on offer (the
//! level's name for a new save, the old name when a save is written over). The popup only holds the text; the
//! save screen draws [`NameView`] and acts on the [`NameAnswer`].

use ss2_core::input::NavInput;

use crate::data_wizard::{TextField, WizardInput};
use crate::geometry::{CANVAS_H, CANVAS_W, Rect, Vec2};
use crate::menu::UiInput;

/// Canvas units per unit of the original's 640 by 480 screen, across and down.
const SX: f32 = CANVAS_W / 640.0;
const SY: f32 = CANVAS_H / 480.0;

/// The longest name, in characters (the field shows all of it).
pub const NAME_MAX_CHARS: usize = 32;

/// The popup's caption, as the original words it (`ETRSSaveGame`).
pub const TITLE: &str = "Enter name";

/// What the popup's input led to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NameAnswer {
    /// Still open.
    Open,
    /// Accepted, with this name (never empty).
    Accepted(String),
    /// Cancelled: nothing is saved.
    Cancelled,
}

/// A button of the popup, for the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Button {
    Ok,
    Cancel,
}

/// A rectangle of the original's screen, stretched to the canvas.
fn stretched(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect {
        x: x * SX,
        y: y * SY,
        w: w * SX,
        h: h * SY,
    }
}

/// The room kept between the box and the keyboard that stands under it, canvas units.
const KEYBOARD_ROOM: f32 = 10.0;

/// The box, the text field and the two buttons. For a finger the keyboard on the screen is taller than the original's text
/// popup leaves room for (T03-146): the whole popup, buttons included, moves up to stand over it.
fn places() -> (Rect, Rect, Rect, Rect) {
    let panel = stretched(130.0, 180.0, 380.0, 130.0);
    let ok = crate::finger::taller(stretched(170.0, 266.0, 130.0, 26.0));
    let cancel = crate::finger::taller(stretched(340.0, 266.0, 130.0, 26.0));
    let lift = if crate::finger::on() {
        let bottom = (panel.y + panel.h).max(ok.y + ok.h);
        let room = crate::touch_keyboard::TouchKeyboard::top(CANVAS_H) - KEYBOARD_ROOM;
        (room - bottom).min(0.0).max(KEYBOARD_ROOM - panel.y)
    } else {
        0.0
    };
    let up = |r: Rect| Rect { y: r.y + lift, ..r };
    (
        up(panel),
        up(stretched(160.0, 222.0, 320.0, 26.0)),
        up(ok),
        up(cancel),
    )
}

/// The popup as the skin draws it; the pointer uses the same rectangles.
#[derive(Clone, Debug, PartialEq)]
pub struct NameView {
    /// The caption.
    pub title: &'static str,
    /// The box around everything.
    pub panel: Rect,
    /// The text field.
    pub field: Rect,
    /// The "ok" button.
    pub ok: Rect,
    /// The "cancel" button.
    pub cancel: Rect,
    /// The typed text.
    pub text: String,
    /// The cursor, in characters from the start.
    pub cursor: usize,
    /// The button under the pointer, if any: `Some(true)` is "ok".
    pub hover_ok: Option<bool>,
}

/// An open "Enter name" popup.
#[derive(Clone, Debug)]
pub struct NameEntry {
    /// The caption.
    title: &'static str,
    field: TextField,
    /// What an empty field stands for; `None`: an empty field is an answer of its own (the caller says what is wrong with it).
    fallback: Option<String>,
    hover: Option<Button>,
    pressed: Option<Button>,
}

impl NameEntry {
    /// A popup with `preset` typed in; an empty answer takes `fallback`.
    pub fn new(preset: &str, fallback: &str) -> Self {
        let mut field = TextField::new(NAME_MAX_CHARS);
        field.set(preset);
        Self {
            title: TITLE,
            field,
            fallback: Some(fallback.to_string()),
            hover: None,
            pressed: None,
        }
    }

    /// A popup under its own caption with `preset` typed in, for a name the caller checks itself (a player's name,
    /// T10-094): accepting an empty field answers with the empty name instead of taking another.
    pub fn titled(title: &'static str, preset: &str) -> Self {
        let mut entry = Self::new(preset, "");
        entry.title = title;
        entry.fallback = None;
        entry
    }

    /// As [`Self::titled`], for a text of at most `max_chars` characters (a server's address, a port; T10-150).
    pub fn limited(title: &'static str, preset: &str, max_chars: usize) -> Self {
        let mut entry = Self::titled(title, "");
        entry.field = TextField::new(max_chars);
        entry.field.set(preset);
        entry
    }

    /// The text typed so far.
    pub fn text(&self) -> &str {
        self.field.text()
    }

    /// What to draw.
    pub fn view(&self) -> NameView {
        let (panel, field, ok, cancel) = places();
        NameView {
            title: self.title,
            panel,
            field,
            ok,
            cancel,
            text: self.field.text().to_string(),
            cursor: self.field.cursor(),
            hover_ok: self.hover.map(|b| b == Button::Ok),
        }
    }

    fn accept(&self) -> NameAnswer {
        let typed = self.field.text().trim();
        let name = match (&self.fallback, typed.is_empty()) {
            (Some(fallback), true) => fallback.trim(),
            _ => typed,
        };
        if name.is_empty() && self.fallback.is_some() {
            // Nothing on offer either: keep the popup open rather than make a nameless save.
            NameAnswer::Open
        } else {
            NameAnswer::Accepted(name.to_string())
        }
    }

    /// Take one input.
    pub fn handle(&mut self, input: WizardInput) -> NameAnswer {
        match input {
            WizardInput::Text(text) => self.field.insert_str(&text),
            WizardInput::Backspace => self.field.backspace(),
            WizardInput::Delete => self.field.delete(),
            WizardInput::Home => self.field.home(),
            WizardInput::End => self.field.end(),
            // A dropped folder means nothing to a name.
            WizardInput::Dropped(_) => {}
            WizardInput::Ui(UiInput::Nav(NavInput::Activate)) => return self.accept(),
            WizardInput::Ui(UiInput::Nav(NavInput::Back)) => return NameAnswer::Cancelled,
            WizardInput::Ui(UiInput::Nav(NavInput::Left)) => self.field.left(),
            WizardInput::Ui(UiInput::Nav(NavInput::Right)) => self.field.right(),
            WizardInput::Ui(UiInput::Nav(_)) => {}
            WizardInput::Ui(UiInput::PointerMoved(p)) => self.hover = Self::button_at(p),
            WizardInput::Ui(UiInput::PointerPressed(p)) => self.pressed = Self::button_at(p),
            WizardInput::Ui(UiInput::PointerReleased(p)) => {
                let pressed = self.pressed.take();
                if pressed.is_some() && pressed == Self::button_at(p) {
                    return match pressed {
                        Some(Button::Ok) => self.accept(),
                        _ => NameAnswer::Cancelled,
                    };
                }
            }
        }
        NameAnswer::Open
    }

    fn button_at(p: Vec2) -> Option<Button> {
        let (_, _, ok, cancel) = places();
        if ok.contains(p) {
            Some(Button::Ok)
        } else if cancel.contains(p) {
            Some(Button::Cancel)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(entry: &mut NameEntry, text: &str) {
        entry.handle(WizardInput::Text(text.to_string()));
    }

    fn enter(entry: &mut NameEntry) -> NameAnswer {
        entry.handle(WizardInput::Ui(UiInput::Nav(NavInput::Activate)))
    }

    fn centre(r: Rect) -> Vec2 {
        Vec2 {
            x: r.x + r.w / 2.0,
            y: r.y + r.h / 2.0,
        }
    }

    #[test]
    fn the_name_on_offer_is_typed_in_and_enter_accepts_it() {
        let mut entry = NameEntry::new("Jungle", "Jungle");
        assert_eq!(entry.text(), "Jungle");
        assert_eq!(entry.view().cursor, 6);
        assert_eq!(enter(&mut entry), NameAnswer::Accepted("Jungle".into()));
    }

    #[test]
    fn typing_and_backspace_edit_the_name() {
        let mut entry = NameEntry::new("Jungle", "Jungle");
        entry.handle(WizardInput::Backspace);
        entry.handle(WizardInput::Backspace);
        typed(&mut entry, "le run");
        assert_eq!(entry.text(), "Jungle run");
        entry.handle(WizardInput::Home);
        entry.handle(WizardInput::Delete);
        typed(&mut entry, "j");
        assert_eq!(enter(&mut entry), NameAnswer::Accepted("jungle run".into()));
    }

    #[test]
    fn an_emptied_field_takes_the_name_on_offer_and_escape_cancels() {
        let mut entry = NameEntry::new("My save", "Old name");
        for _ in 0..20 {
            entry.handle(WizardInput::Backspace);
        }
        assert_eq!(entry.text(), "");
        assert_eq!(enter(&mut entry), NameAnswer::Accepted("Old name".into()));
        let back = WizardInput::Ui(UiInput::Nav(NavInput::Back));
        assert_eq!(entry.handle(back), NameAnswer::Cancelled);
    }

    #[test]
    fn a_titled_popup_answers_an_empty_name_as_it_is() {
        let mut entry = NameEntry::titled("NEW PROFILE", "");
        assert_eq!(entry.view().title, "NEW PROFILE");
        assert_eq!(enter(&mut entry), NameAnswer::Accepted(String::new()));
        typed(&mut entry, " Sam ");
        assert_eq!(enter(&mut entry), NameAnswer::Accepted("Sam".into()));
    }

    #[test]
    fn spaces_around_the_name_are_dropped_and_a_blank_name_is_not_one() {
        let mut entry = NameEntry::new("  Hi  ", "x");
        assert_eq!(enter(&mut entry), NameAnswer::Accepted("Hi".into()));
        let mut entry = NameEntry::new("   ", "");
        assert_eq!(enter(&mut entry), NameAnswer::Open);
    }

    #[test]
    fn the_name_has_a_length_limit_and_no_control_characters() {
        let mut entry = NameEntry::new("", "x");
        typed(&mut entry, &"a".repeat(NAME_MAX_CHARS + 10));
        assert_eq!(entry.text().chars().count(), NAME_MAX_CHARS);
        let mut entry = NameEntry::new("", "x");
        typed(&mut entry, "a\nb\tc");
        assert_eq!(entry.text(), "abc");
    }

    /// T03-146: for a finger the whole popup, its field and buttons, stands above the keyboard on the screen, which is as tall as
    /// a thumb needs; without a finger it is where the original has it.
    #[test]
    fn for_a_finger_the_popup_stands_above_the_keyboard() {
        use crate::touch_keyboard::TouchKeyboard;
        let entry = NameEntry::new("Jungle", "Jungle");
        let plain = entry.view();
        assert_eq!(plain.panel.y, 180.0 * SY, "the original's place");
        // 446 pixels to the inch, 1.13 pixels to the unit.
        let press = crate::finger::units_of_mm(crate::finger::AIM_MM, 446.0, 1220.0 / 1080.0);
        crate::finger::with_press(Some(press), || {
            let top = TouchKeyboard::top(CANVAS_H);
            let view = entry.view();
            for rect in [view.panel, view.field, view.ok, view.cancel] {
                assert!(
                    rect.y + rect.h <= top,
                    "{rect:?} is under the keyboard at {top}"
                );
            }
            assert!(view.panel.y >= 0.0);
            // What is on the box is still where the box says: the buttons answer there.
            let ui = |i| WizardInput::Ui(i);
            let mut entry = NameEntry::new("Jungle", "Jungle");
            entry.handle(ui(UiInput::PointerPressed(centre(view.ok))));
            assert_eq!(
                entry.handle(ui(UiInput::PointerReleased(centre(view.ok)))),
                NameAnswer::Accepted("Jungle".into())
            );
        });
    }

    #[test]
    fn the_pointer_answers_on_release_over_the_button_it_went_down_on() {
        let mut entry = NameEntry::new("Jungle", "Jungle");
        let view = entry.view();
        let (ok, cancel) = (centre(view.ok), centre(view.cancel));
        let ui = |i| WizardInput::Ui(i);
        entry.handle(ui(UiInput::PointerMoved(ok)));
        assert_eq!(entry.view().hover_ok, Some(true));
        entry.handle(ui(UiInput::PointerPressed(ok)));
        assert_eq!(
            entry.handle(ui(UiInput::PointerReleased(cancel))),
            NameAnswer::Open
        );
        entry.handle(ui(UiInput::PointerPressed(ok)));
        assert_eq!(
            entry.handle(ui(UiInput::PointerReleased(ok))),
            NameAnswer::Accepted("Jungle".into())
        );
        entry.handle(ui(UiInput::PointerPressed(cancel)));
        assert_eq!(
            entry.handle(ui(UiInput::PointerReleased(cancel))),
            NameAnswer::Cancelled
        );
    }
}
