//! What a screen's button bar offers besides choosing and going back (T10-166): two actions, each with a key of its
//! own on the keyboard, the pad's X and Y, and a place in the bar the mouse can press. The server list has both
//! ("specify IP", "create match"), the profile list too ("new", "delete"), the difficulty screen the first ("settings").

use crate::draw::{DrawList, Quad, TextAlign, TextRun};
use crate::geometry::{CANVAS_H, CANVAS_W, Rect, Vec2};
use crate::theme;

/// Where "back" of the button bar is pressed, for the bar that begins at `left` on the original's 640 wide screen (48.5, or
/// 169 in the boxes of the in-game menu); as tall as a thumb needs with a finger (T03-106).
pub(crate) fn bar_back(left: f32) -> Rect {
    crate::finger::taller(Rect {
        x: left * CANVAS_W / 640.0,
        y: 408.5 * CANVAS_H / 480.0,
        w: 90.0 * CANVAS_W / 640.0,
        h: 32.0 * CANVAS_H / 480.0,
    })
}

/// The top of the line a list page has over its button bar, canvas units: where the original's pages put their small texts
/// (386 on the 480 high screen), or higher where a finger's taller buttons start sooner.
pub(crate) fn hint_top() -> f32 {
    (386.0 * CANVAS_H / 480.0).min(bar_back(BAR_LEFT).y - 34.0)
}

/// The left edge of [`bar_back`] on a whole page.
pub(crate) const BAR_LEFT: f32 = 48.5;

/// "back" on the two pages that have no button bar (the level list and the set-up of a game), for a finger only
/// (T03-112): a phone has no Esc key and no right button, and its own back gesture is not to be seen.
pub(crate) fn finger_back() -> Option<Rect> {
    crate::finger::on().then(|| bar_back(BAR_LEFT))
}

/// Draw [`finger_back`].
pub(crate) fn draw_finger_back(out: &mut DrawList) {
    let Some(rect) = finger_back() else { return };
    out.quads.push(Quad {
        rect,
        color: theme::IDLE,
    });
    let size = 32.0;
    out.texts.push(TextRun {
        pos: Vec2 {
            x: rect.x + rect.w / 2.0,
            y: rect.y + (rect.h - size * 1.25) / 2.0,
        },
        text: "back".into(),
        size,
        color: theme::TEXT,
        align: TextAlign::Center,
        wrap: None,
        spans: Vec::new(),
    });
}

/// One of the two side actions of a button bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// The one at the left: X on a pad.
    First,
    /// The one at the right: Y on a pad.
    Second,
}

impl Side {
    /// Both.
    pub const ALL: [Self; 2] = [Self::First, Self::Second];

    /// Its place in the bar, in canvas units.
    pub fn rect(self) -> Rect {
        let (x, w) = match self {
            Self::First => (165.0, 130.0),
            Self::Second => (345.0, 140.0),
        };
        // With a finger the area is as tall as a thumb needs (T03-106); the words stay where they are.
        crate::finger::taller(Rect {
            x: x * CANVAS_W / 640.0,
            y: 408.5 * CANVAS_H / 480.0,
            w: w * CANVAS_W / 640.0,
            h: 32.0 * CANVAS_H / 480.0,
        })
    }

    /// The action at `p`.
    pub fn at(p: Vec2) -> Option<Self> {
        Self::ALL.into_iter().find(|side| side.rect().contains(p))
    }
}
