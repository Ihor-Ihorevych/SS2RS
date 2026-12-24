//! Which item of a screen a direction leads to: by the screen's geometry, not by the order of a list, as the original
//! picks it (`docs/re/gui.md`, "Run time").

use crate::geometry::{CANVAS_H, CANVAS_W, Rect};
use ss2_core::input::NavInput;

/// The item that `dir` leads to from item `from`, among the items `can` accepts; `None` if `dir` is not a direction
/// or leads nowhere.
///
/// An item is ahead if its centre is ahead of the focused one's (distance along the direction above zero) and no more
/// than twice that distance to the side; the nearest in a straight line wins, the first of two equally near. With
/// nothing ahead the focus wraps: the same search from a canvas further back, among the items behind. Stand-ins:
/// how far back the original starts that search was not read, and taking only items behind (so left and right do
/// nothing in a column) is our choice.
pub(crate) fn neighbour(
    rects: &[Rect],
    can: impl Fn(usize) -> bool,
    from: usize,
    dir: NavInput,
) -> Option<usize> {
    // Unit vector of the direction, and the canvas's size along it.
    let (ux, uy, span) = match dir {
        NavInput::Up => (0.0, -1.0, CANVAS_H),
        NavInput::Down => (0.0, 1.0, CANVAS_H),
        NavInput::Left => (-1.0, 0.0, CANVAS_W),
        NavInput::Right => (1.0, 0.0, CANVAS_W),
        NavInput::Activate | NavInput::Back => return None,
    };
    let centre = |r: &Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let (fx, fy) = centre(rects.get(from)?);
    // Distance ahead of, and to the side of, the focused item's centre.
    let offset = |i: usize| {
        let (x, y) = centre(&rects[i]);
        let (dx, dy) = (x - fx, y - fy);
        (dx * ux + dy * uy, (dx * uy - dy * ux).abs())
    };
    // The nearest item seen from a point `back` behind the focused one.
    let nearest = |back: f32, behind: bool| {
        (0..rects.len())
            .filter(|&i| i != from && can(i))
            .filter_map(|i| {
                let (ahead, side) = offset(i);
                // Only an item behind the focused one is a wrap: a column has nothing to wrap to sideways.
                if behind && ahead >= 0.0 {
                    return None;
                }
                let ahead = ahead + back;
                (ahead > 0.0 && side <= 2.0 * ahead).then_some((i, ahead * ahead + side * side))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    };
    nearest(0.0, false).or_else(|| nearest(span, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Items 100 by 40 with their top left corners at the given points.
    fn at(points: &[(f32, f32)]) -> Vec<Rect> {
        points
            .iter()
            .map(|&(x, y)| Rect {
                x,
                y,
                w: 100.0,
                h: 40.0,
            })
            .collect()
    }

    fn go(rects: &[Rect], from: usize, dir: NavInput) -> Option<usize> {
        neighbour(rects, |_| true, from, dir)
    }

    #[test]
    fn the_nearest_item_ahead_wins_whatever_its_place_in_the_list() {
        // Listed bottom row first, two columns.
        let r = at(&[(0.0, 100.0), (300.0, 100.0), (0.0, 0.0), (300.0, 0.0)]);
        assert_eq!(go(&r, 2, NavInput::Down), Some(0));
        assert_eq!(go(&r, 2, NavInput::Right), Some(3));
        assert_eq!(go(&r, 1, NavInput::Up), Some(3));
        assert_eq!(go(&r, 1, NavInput::Left), Some(0));
    }

    #[test]
    fn an_item_more_than_twice_as_far_to_the_side_is_not_ahead() {
        // Item 1 is 50 down and 101 to the side; item 2 is farther but straight below.
        let r = at(&[(0.0, 0.0), (101.0, 50.0), (0.0, 400.0)]);
        assert_eq!(go(&r, 0, NavInput::Down), Some(2));
        let r = at(&[(0.0, 0.0), (100.0, 50.0), (0.0, 400.0)]);
        assert_eq!(go(&r, 0, NavInput::Down), Some(1));
    }

    #[test]
    fn with_nothing_ahead_the_focus_wraps_to_the_far_end() {
        let r = at(&[(0.0, 0.0), (0.0, 100.0), (0.0, 200.0)]);
        assert_eq!(go(&r, 2, NavInput::Down), Some(0));
        assert_eq!(go(&r, 0, NavInput::Up), Some(2));
    }

    #[test]
    fn a_column_has_no_neighbour_to_the_side_and_disabled_items_are_passed_over() {
        let r = at(&[(0.0, 0.0), (0.0, 100.0), (0.0, 200.0)]);
        assert_eq!(go(&r, 1, NavInput::Left), None);
        assert_eq!(go(&r, 1, NavInput::Right), None);
        assert_eq!(go(&r, 1, NavInput::Activate), None);
        assert_eq!(neighbour(&r, |i| i != 1, 0, NavInput::Down), Some(2));
        assert_eq!(neighbour(&r, |i| i == 0, 0, NavInput::Down), None);
    }
}
