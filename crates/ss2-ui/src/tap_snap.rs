//! Where a finger's tap goes when it just misses a row of a list (T03-072): on a phone the rows are about 3 mm
//! tall. Only the app's touch path asks this; the mouse and the pad are as they were.

use crate::geometry::{Rect, Vec2};

/// The share of a row's height a tap may miss it by.
const ROW_SHARE: f32 = 1.0 / 3.0;

/// How far `p` is from `rect`, 0 inside it.
fn distance(rect: Rect, p: Vec2) -> f32 {
    let dx = (rect.x - p.x).max(p.x - (rect.x + rect.w)).max(0.0);
    let dy = (rect.y - p.y).max(p.y - (rect.y + rect.h)).max(0.0);
    dx.hypot(dy)
}

/// `p`, or the closest point inside the nearest of `rows` when `p` misses every row by no more than a third of
/// that row's height and `reach` (canvas units), whichever is smaller. A tap on one of `buttons` (they delete or
/// leave), or as close to one, stays where it is: it is never moved across the border between list and button.
pub(crate) fn snap(
    p: Vec2,
    reach: f32,
    rows: impl IntoIterator<Item = Rect>,
    buttons: &[Rect],
) -> Vec2 {
    let mut best: Option<(f32, Rect)> = None;
    for row in rows {
        let d = distance(row, p);
        if row.contains(p) {
            return p;
        }
        if d <= reach.min(row.h * ROW_SHARE) && best.is_none_or(|(b, _)| d < b) {
            best = Some((d, row));
        }
    }
    let Some((_, row)) = best else { return p };
    let near_button = buttons
        .iter()
        .any(|&b| distance(b, p) <= reach.min(row.h * ROW_SHARE));
    if near_button {
        return p;
    }
    // Half a unit inside: a rectangle does not contain its right and bottom edges.
    Vec2 {
        x: p.x.clamp(row.x + 0.5, row.x + row.w - 0.5),
        y: p.y.clamp(row.y + 0.5, row.y + row.h - 0.5),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(y: f32) -> Rect {
        Rect {
            x: 100.0,
            y,
            w: 200.0,
            h: 48.0,
        }
    }

    fn at(x: f32, y: f32) -> Vec2 {
        Vec2 { x, y }
    }

    #[test]
    fn a_near_miss_goes_to_the_nearest_row_and_no_further() {
        let rows = [rect(100.0), rect(160.0)];
        let go = |p, reach| snap(p, reach, rows, &[]);
        // On a row: unchanged.
        assert_eq!(go(at(150.0, 120.0), 100.0), at(150.0, 120.0));
        // In the gap, nearer the lower row.
        assert_eq!(go(at(150.0, 157.0), 100.0), at(150.0, 160.5));
        // Above the first and left of the list.
        assert_eq!(go(at(90.0, 90.0), 100.0), at(100.5, 100.5));
        // Further than a third of a row, then further than the reach.
        assert_eq!(go(at(150.0, 83.0), 100.0), at(150.0, 83.0));
        assert_eq!(go(at(150.0, 92.0), 5.0), at(150.0, 92.0));
    }

    #[test]
    fn a_tap_by_a_button_stays() {
        let button = [rect(40.0)];
        // Between the button (ends at 88) and the row (starts at 100).
        let p = at(150.0, 97.0);
        assert_eq!(snap(p, 100.0, [rect(100.0)], &button), p);
        assert_ne!(snap(p, 100.0, [rect(100.0)], &[]), p);
    }
}
