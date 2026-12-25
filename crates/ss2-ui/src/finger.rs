//! What a finger needs of a menu (T03-106): with the touch controls on, nothing that is pressed may be smaller than a thumb.
//!
//! A phone's screen of 2400 by 1080 pixels at some 395 to the inch makes one canvas unit of the menus 0.064 mm, and the rows
//! of the original's lists (about 50 units) 3 mm tall. The menus lay themselves out for the pointer as the original does and
//! ask this module for the one number that changes it: the least height of anything that is pressed, in canvas units
//! ([`press`]). It is `None` while the touch controls are off, and then every layout is what it always was, to the pixel.
//!
//! The number is kept per thread: the host sets it on the thread that lays the menus out and draws them (the app's), and a
//! test sets it on its own with [`with_press`], so that one test cannot change the layout another one measures.

use std::cell::Cell;

use crate::geometry::{Rect, Vec2};

/// The least a thumb needs, in millimetres: what a pressed thing is never smaller than.
pub const LEAST_MM: f32 = 7.0;
/// What the menus aim at, in millimetres: a little more than [`LEAST_MM`], because the density an Android phone reports is
/// not always the one of its glass.
pub const AIM_MM: f32 = 7.5;

thread_local! {
    static PRESS: Cell<Option<f32>> = const { Cell::new(None) };
}

/// Say how tall a pressed thing is at least, in canvas units; `None` when there is no finger (the PC's menus).
pub fn set_press(units: Option<f32>) {
    let units = units.filter(|u| u.is_finite() && *u > 0.0);
    PRESS.with(|p| p.set(units));
}

/// The least height of a pressed thing in canvas units, `None` without a finger.
pub fn press() -> Option<f32> {
    PRESS.with(Cell::get)
}

/// Whether the menus are laid out for a finger.
pub fn on() -> bool {
    press().is_some()
}

/// Run `f` with the least height `units`, and put back what was.
pub fn with_press<R>(units: Option<f32>, f: impl FnOnce() -> R) -> R {
    let before = press();
    set_press(units);
    let result = f();
    set_press(before);
    result
}

/// How many canvas units `mm` millimetres are on a display of `pixels_per_inch` pixels to the inch whose canvas is drawn
/// `canvas_scale` pixels to the unit.
pub fn units_of_mm(mm: f32, pixels_per_inch: f32, canvas_scale: f32) -> f32 {
    mm / 25.4 * pixels_per_inch / canvas_scale
}

/// The pitch of a list's rows: `base`, or the least a finger needs when that is more.
pub fn pitch(base: f32) -> f32 {
    press().map_or(base, |p| base.max(p))
}

/// The height of a row of that pitch: the gap `base_pitch - base_height` of the original's list stays, but a small one, so
/// that the row itself is never under what a thumb needs (the gaps of some lists are as wide as 10 units, 0.6 mm).
pub fn row_height(base_pitch: f32, base_height: f32) -> f32 {
    match press() {
        Some(p) if p > base_pitch => p - (base_pitch - base_height).min(p * 0.03),
        _ => base_height,
    }
}

/// How many rows of a list that shows `base_rows` rows of `base_pitch` fit in the same height at the pitch a finger needs.
/// A list never shows fewer than `least` rows (a phone's page is scrolled by dragging) nor more than it showed.
pub fn rows(base_rows: usize, base_pitch: f32, least: usize) -> usize {
    match press() {
        None => base_rows,
        Some(p) if p <= base_pitch => base_rows,
        Some(p) => {
            let fit = (base_rows as f32 * base_pitch / p).floor() as usize;
            fit.max(least.min(base_rows)).min(base_rows)
        }
    }
}

/// `rect` made as tall (and as wide) as a finger needs, around its own middle; unchanged without a finger or when it is
/// big enough already. For a thing that stands alone: a button, a link. Rows of a list change their pitch instead.
pub fn grown(rect: Rect) -> Rect {
    let Some(least) = press() else { return rect };
    let (w, h) = (rect.w.max(least), rect.h.max(least));
    Rect {
        x: rect.x - (w - rect.w) / 2.0,
        y: rect.y - (h - rect.h) / 2.0,
        w,
        h,
    }
}

/// `rect` made as tall as a finger needs around its own middle, as wide as it was.
pub fn taller(rect: Rect) -> Rect {
    let Some(least) = press() else { return rect };
    let h = rect.h.max(least);
    Rect {
        y: rect.y - (h - rect.h) / 2.0,
        h,
        ..rect
    }
}

/// `rect` made as tall as a finger needs but with the extra put on the side of `toward` (`-1` up, `1` down); for the buttons
/// at the edge of the screen, whose free side is the one that grows.
pub fn taller_toward(rect: Rect, toward: f32) -> Rect {
    let Some(least) = press() else { return rect };
    let h = rect.h.max(least);
    let extra = h - rect.h;
    Rect {
        y: if toward < 0.0 { rect.y - extra } else { rect.y },
        h,
        ..rect
    }
}

/// How many times larger the mark that says "the list goes on" is drawn for a finger: on a phone it is the only sign that a
/// list has to be dragged, and at the size of the original's it is a speck.
pub const MARK_SCALE: f32 = 2.4;

/// The size of that mark: `base`, or [`MARK_SCALE`] times that for a finger.
pub fn mark(base: f32) -> f32 {
    if on() { base * MARK_SCALE } else { base }
}

/// The top of the small text that marks a row (`rect`) as the last in view, `half` being half its height: the row's own top,
/// as the original's low rows have it, and the middle of a finger's tall one.
pub fn mark_top(rect: Rect, half: f32) -> f32 {
    if on() {
        rect.y + rect.h / 2.0 - half
    } else {
        rect.y
    }
}

/// The middle of `rect`.
pub fn centre(rect: Rect) -> Vec2 {
    Vec2 {
        x: rect.x + rect.w / 2.0,
        y: rect.y + rect.h / 2.0,
    }
}

/// A stack of things pressed one under the other: where each is when they have to be bigger than the original's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stack {
    /// How many columns the stack is broken into (1 when it fits as it is).
    pub columns: usize,
    /// Rows in view in a column.
    pub rows: usize,
    /// Distance from one row to the next, canvas units.
    pub pitch: f32,
    /// The top of the first row, canvas units.
    pub top: f32,
    /// How many things there are.
    pub count: usize,
}

impl Stack {
    /// The stack of `count` items that the original lays out from `top` at `base_pitch`, with `bottom` the lowest the
    /// stack may reach and `highest` the highest it may start; `None` when there is no finger or the original's own
    /// pitch is a finger's already.
    ///
    /// The pitch is the finger's; the stack keeps `top` when it fits above `bottom`, moves up as far as `highest` when
    /// that makes it fit, and is broken into at most `max_columns` columns when it still does not. A stack that does
    /// not fit even so shows [`Stack::rows`] rows of one column and is scrolled ([`Stack::scrolls`]).
    pub fn for_finger(
        count: usize,
        top: f32,
        base_pitch: f32,
        highest: f32,
        bottom: f32,
        max_columns: usize,
    ) -> Option<Self> {
        let pitch = press().filter(|p| *p > base_pitch)?;
        let fit = (((bottom - highest) / pitch).floor() as usize).max(1);
        let columns = count.div_ceil(fit).clamp(1, max_columns.max(1));
        let rows = count.div_ceil(columns).min(fit).max(1);
        let top = top.min(bottom - rows as f32 * pitch).max(highest);
        Some(Self {
            columns,
            rows,
            pitch,
            top,
            count,
        })
    }

    /// Whether some of the things are out of view (a single column that has to be dragged).
    pub fn scrolls(&self) -> bool {
        self.columns * self.rows < self.count
    }

    /// The first thing in view, at most; `scroll` is what the host remembers.
    pub fn first(&self, scroll: usize) -> usize {
        scroll.min(self.count.saturating_sub(self.rows))
    }

    /// The column and the row of item `index` when `first` is the first thing in view (columns are filled one after the
    /// other); `None` for one that is not in view.
    pub fn cell(&self, index: usize, first: usize) -> Option<(usize, usize)> {
        let at = index.checked_sub(first)?;
        let (column, row) = (at / self.rows, at % self.rows);
        (column < self.columns).then_some((column, row))
    }

    /// The top of item `index`'s row, if it is in view.
    pub fn y(&self, index: usize, first: usize) -> Option<f32> {
        let (_, row) = self.cell(index, first)?;
        Some(self.top + row as f32 * self.pitch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_finger_everything_is_as_it_was() {
        assert_eq!(press(), None);
        assert_eq!(pitch(54.0), 54.0);
        assert_eq!(row_height(54.0, 51.75), 51.75);
        assert_eq!(rows(11, 54.0, 3), 11);
        let r = Rect {
            x: 1.0,
            y: 2.0,
            w: 3.0,
            h: 4.0,
        };
        assert_eq!(grown(r), r);
        assert_eq!(taller(r), r);
        assert_eq!(taller_toward(r, 1.0), r);
        assert_eq!(Stack::for_finger(10, 300.0, 56.0, 300.0, 900.0, 2), None);
    }

    #[test]
    fn a_finger_makes_rows_bigger_and_shows_fewer() {
        with_press(Some(117.0), || {
            assert_eq!(pitch(54.0), 117.0);
            assert_eq!(pitch(200.0), 200.0);
            assert!((row_height(54.0, 51.75) - 114.75).abs() < 1e-3);
            // 11 rows of 54 are 594 units: five of 117.
            assert_eq!(rows(11, 54.0, 3), 5);
            // Never fewer than `least`, never more than the original shows.
            assert_eq!(rows(11, 54.0, 6), 6);
            assert_eq!(rows(4, 54.0, 6), 4);
            assert_eq!(rows(11, 200.0, 3), 11);
        });
        assert_eq!(press(), None);
    }

    #[test]
    fn a_button_grows_around_its_middle_and_a_bad_number_is_no_finger() {
        let r = Rect {
            x: 100.0,
            y: 100.0,
            w: 270.0,
            h: 72.0,
        };
        with_press(Some(117.0), || {
            let g = grown(r);
            assert_eq!((g.x, g.w), (100.0, 270.0));
            assert_eq!((g.y, g.h), (77.5, 117.0));
            assert_eq!(centre(g), centre(r));
            let t = taller_toward(r, 1.0);
            assert_eq!((t.y, t.h), (100.0, 117.0));
            let t = taller_toward(r, -1.0);
            assert_eq!((t.y, t.h), (55.0, 117.0));
        });
        for bad in [f32::NAN, 0.0, -3.0, f32::INFINITY] {
            with_press(Some(bad), || assert!(!on(), "{bad}"));
        }
    }

    #[test]
    fn a_stack_that_does_not_fit_breaks_into_columns_or_scrolls() {
        with_press(Some(117.0), || {
            // Ten items from 346 down, nothing below 900: four rows of 117 fit between 330 and 900 ...
            let s = Stack::for_finger(10, 346.0, 56.0, 330.0, 900.0, 3).unwrap();
            assert_eq!((s.columns, s.rows), (3, 4));
            assert!(!s.scrolls());
            // ... and in one column they scroll.
            let s = Stack::for_finger(10, 346.0, 56.0, 330.0, 900.0, 1).unwrap();
            assert_eq!((s.columns, s.rows), (1, 4));
            assert!(s.scrolls());
            assert!(s.top >= 330.0 && s.top + 4.0 * s.pitch <= 900.0 + 1e-3);
            assert_eq!(s.first(99), 6);
            assert_eq!(s.cell(2, 0), Some((0, 2)));
            assert_eq!(s.cell(2, 1), Some((0, 1)));
            assert_eq!(s.cell(4, 0), None, "below the window");
            assert_eq!(s.cell(0, 1), None, "above the window");
            assert!(s.y(5, 2).unwrap() > s.y(4, 2).unwrap());
            // Seven in two columns of four and three.
            let s = Stack::for_finger(7, 300.0, 67.0, 262.0, 818.0, 2).unwrap();
            assert_eq!((s.columns, s.rows), (2, 4));
            assert_eq!(s.cell(3, 0), Some((0, 3)));
            assert_eq!(s.cell(4, 0), Some((1, 0)));
            // Three items that fit keep their top.
            let s = Stack::for_finger(3, 500.0, 67.0, 330.0, 900.0, 1).unwrap();
            assert_eq!((s.columns, s.rows, s.top), (1, 3, 500.0));
            // ... and move up when they would reach past the bottom.
            let s = Stack::for_finger(5, 700.0, 56.0, 330.0, 920.0, 1).unwrap();
            assert_eq!(s.top, 920.0 - 5.0 * 117.0);
        });
    }
}
