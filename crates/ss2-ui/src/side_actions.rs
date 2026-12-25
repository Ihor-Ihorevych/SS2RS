//! What a screen's button bar offers besides choosing and going back (T10-166): two actions, each with a key of its
//! own on the keyboard, the pad's X and Y, and a place in the bar the mouse can press. The server list has both
//! ("specify IP", "create match"), the profile list too ("new", "delete"), the difficulty screen the first ("settings").

use crate::geometry::{CANVAS_H, CANVAS_W, Rect, Vec2};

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
