//! The "OK" popup of the original's menus (T10-094): a message and one button, over the screen that said it. The
//! profile screen uses it for a name that is too short or taken and for a full list of profiles.
//!
//! As the original's popups do, the Back key is swallowed: only the button (Enter, or a click on it) closes it.

use ss2_core::input::NavInput;

use crate::geometry::{CANVAS_H, CANVAS_W, Rect, Vec2};
use crate::menu::UiInput;

/// Canvas units per unit of the original's 640 by 480 screen, across and down.
const SX: f32 = CANVAS_W / 640.0;
const SY: f32 = CANVAS_H / 480.0;

/// The most characters on a line of the message.
const LINE_CHARS: usize = 46;

/// A rectangle of the original's screen, stretched to the canvas.
fn stretched(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect {
        x: x * SX,
        y: y * SY,
        w: w * SX,
        h: h * SY,
    }
}

/// The box and its button, where the original's `CPopupMenuOk` has them: the box of the in-game menu (338 by 256 around the middle of the screen) and OK,
/// 100 by 32 with its middle at 320 across and 333 down.
fn places() -> (Rect, Rect) {
    (
        stretched(151.0, 112.0, 338.0, 256.0),
        crate::finger::taller(stretched(270.0, 317.0, 100.0, 32.0)),
    )
}

/// `text` broken into lines of at most `width` characters at its spaces (a longer word keeps a line to itself).
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(line) if line.chars().count() + 1 + word.chars().count() <= width => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_string()),
        }
    }
    lines
}

/// The popup as the skin draws it; the pointer uses the same rectangles.
#[derive(Clone, Debug, PartialEq)]
pub struct NoticeView {
    /// The message, in lines.
    pub lines: Vec<String>,
    /// The box around everything.
    pub panel: Rect,
    /// The "ok" button (always the focused one).
    pub ok: Rect,
}

/// An open message with its "ok".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    text: String,
    /// The pointer went down on the button.
    pressed: bool,
}

impl Notice {
    /// A popup saying `text`.
    pub fn new(text: &str) -> Self {
        Self {
            text: text.to_string(),
            pressed: false,
        }
    }

    /// The message.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// What to draw.
    pub fn view(&self) -> NoticeView {
        let (panel, ok) = places();
        NoticeView {
            lines: wrap(&self.text, LINE_CHARS),
            panel,
            ok,
        }
    }

    /// Take one input; `true` when the player answered it.
    pub fn handle(&mut self, input: UiInput) -> bool {
        let (_, ok) = places();
        let over = |p: Vec2| ok.contains(p);
        match input {
            UiInput::Nav(NavInput::Activate) => return true,
            UiInput::Nav(_) | UiInput::PointerMoved(_) => {}
            UiInput::PointerPressed(p) => self.pressed = over(p),
            UiInput::PointerReleased(p) => {
                if std::mem::take(&mut self.pressed) && over(p) {
                    return true;
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_message_is_broken_at_its_spaces() {
        let lines = wrap("Player name is too short. Please type in valid name.", 30);
        assert_eq!(
            lines,
            ["Player name is too short.", "Please type in valid name."]
        );
        assert_eq!(wrap("", 10), Vec::<String>::new());
        assert_eq!(wrap("unbreakable", 4), ["unbreakable"]);
    }

    #[test]
    fn only_the_button_answers_and_back_is_swallowed() {
        let mut notice = Notice::new("Too short.");
        assert!(!notice.handle(UiInput::Nav(NavInput::Back)));
        assert!(!notice.handle(UiInput::Nav(NavInput::Down)));
        let (_, ok) = places();
        let inside = Vec2 {
            x: ok.x + ok.w / 2.0,
            y: ok.y + ok.h / 2.0,
        };
        let away = Vec2 { x: 5.0, y: 5.0 };
        notice.handle(UiInput::PointerPressed(inside));
        assert!(!notice.handle(UiInput::PointerReleased(away)));
        notice.handle(UiInput::PointerPressed(inside));
        assert!(notice.handle(UiInput::PointerReleased(inside)));
        assert!(notice.handle(UiInput::Nav(NavInput::Activate)));
    }
}
