//! The page of the player's own settings (T10-095): what the original's "Profile Settings" opens once a profile is chosen (`SProfileOptionsMenuScreen`).
//! It is a page of links, the main menu's way: change name, keyboard and mouse controls, controller controls, advanced options, and the button for the
//! multiplayer characters. The page lives inside the [`ProfileScreen`](crate::profile_screen::ProfileScreen), which holds the names and the popup that
//! changes one.
//!
//! The positions are those of the original's layout (640 by 480 units): the links stand in the middle, 256 wide and 25 apart from 195, the button of the
//! characters 479 wide under them, the caption and the logo as on the other list screens.

use crate::finger::Stack;
use crate::geometry::{CANVAS_H, CANVAS_W, Rect};

const SX: f32 = CANVAS_W / 640.0;
const SY: f32 = CANVAS_H / 480.0;

/// The caption of the page (`ProfileOptions.lblCaption`).
pub const CAPTION: &str = "PROFILE SETTINGS";

/// What a link of the page opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HubLink {
    /// The name of the profile (a popup over the page, as the original's name entry).
    ChangeName,
    /// The keyboard and mouse controls.
    Controls,
    /// The controller's controls.
    Controller,
    /// The profile's input and view options.
    Advanced,
    /// Who the player looks like in a multiplayer game.
    Characters,
}

/// The links, top to bottom as the original's layout puts them (its gadget list reads name, controls, advanced options, controller, but the positions put
/// the controller above the advanced options).
pub const LINKS: [HubLink; 5] = [
    HubLink::ChangeName,
    HubLink::Controls,
    HubLink::Controller,
    HubLink::Advanced,
    HubLink::Characters,
];

impl HubLink {
    /// What the link says (`ProfileOptions.*.Name`).
    pub fn label(self) -> &'static str {
        match self {
            HubLink::ChangeName => "CHANGE NAME",
            HubLink::Controls => "KEYBOARD & MOUSE CONTROLS",
            HubLink::Controller => "CONTROLLER CONTROLS",
            HubLink::Advanced => "ADVANCED OPTIONS",
            HubLink::Characters => "MULTIPLAYER CHARACTERS",
        }
    }

    /// The width of the gadget, in the original's units.
    fn width(self) -> f32 {
        if self == HubLink::Characters {
            479.0
        } else {
            256.0
        }
    }
}

/// Where link number `i` is, in canvas units: the gadget's middle is 195 units down for the first and 25 more for each after it, and the pointer's area is 25 high, as the links of the main menu have it.
pub fn link_rect(i: usize) -> Rect {
    let width = LINKS.get(i).map_or(256.0, |l| l.width());
    let middle = 195.0 + 25.0 * i as f32;
    let rect = Rect {
        x: (320.0 - width / 2.0) * SX,
        y: (middle - 16.0) * SY,
        w: width * SX,
        h: 25.0 * SY,
    };
    // With a finger the links are as tall as it needs, in a stack that stands where the room is (T03-106).
    match Stack::for_finger(LINKS.len(), (195.0 - 16.0) * SY, 25.0 * SY, 222.0, 822.0, 1) {
        Some(stack) => Rect {
            y: stack.top + i as f32 * stack.pitch,
            h: stack.pitch,
            ..rect
        },
        None => rect,
    }
}

/// One link to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct HubRow {
    /// Where it is.
    pub rect: Rect,
    /// What it says.
    pub label: &'static str,
    /// Whether it has the focus.
    pub focused: bool,
}

/// The page to draw: the links, the focused one marked.
pub fn rows(focus: usize) -> Vec<HubRow> {
    LINKS
        .iter()
        .enumerate()
        .map(|(i, link)| HubRow {
            rect: link_rect(i),
            label: link.label(),
            focused: i == focus,
        })
        .collect()
}

/// The link under the point `p`, if any.
pub fn link_at(p: crate::geometry::Vec2) -> Option<usize> {
    (0..LINKS.len()).find(|&i| link_rect(i).contains(p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Vec2;

    #[test]
    fn the_links_stand_where_the_original_puts_them() {
        // Middles at 195, 220, 245, 270 and 295 of the 480 units: the tops are 16 above.
        for (i, middle) in [195.0, 220.0, 245.0, 270.0, 295.0].into_iter().enumerate() {
            let r = link_rect(i);
            assert!((r.y / SY - (middle - 16.0)).abs() < 1e-3, "link {i}");
        }
        let (wide, narrow) = (link_rect(4), link_rect(0));
        assert!(wide.w > narrow.w);
        assert!((narrow.x + narrow.w / 2.0 - 320.0 * SX).abs() < 1e-3);
    }

    #[test]
    fn a_point_finds_its_link() {
        for i in 0..LINKS.len() {
            let r = link_rect(i);
            let middle = Vec2 {
                x: r.x + r.w / 2.0,
                y: r.y + r.h / 2.0,
            };
            assert_eq!(link_at(middle), Some(i));
        }
        assert_eq!(link_at(Vec2 { x: 1.0, y: 1.0 }), None);
    }
}
