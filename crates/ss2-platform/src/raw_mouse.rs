//! Which of the mouse's raw movements count (T03-116).
//!
//! An X server hands a program that holds the pointer every raw movement twice: once through the hold, and once more to
//! the listener on the whole screen that `winit` sets up for it. The two come right after each other and are the same to
//! the last digit, and `winit` passes both on: the camera turned twice as far as the mouse said. With the pointer free
//! each comes once, as everywhere else. (Measured with a mouse of known steps on X.Org 21 under three window managers.)

/// How sure one has to be that this server says everything once: [`RawMouse::alone`] past this ends the pairing.
const SAYS_IT_ONCE: u32 = 100;

/// Counts a movement that is told twice once.
#[derive(Debug, Default)]
pub(crate) struct RawMouse {
    /// The movement that waits for its double.
    last: Option<(f64, f64)>,
    /// Up by four for a movement whose double did not come, down by one for a pair.
    alone: u32,
    /// The doubles do not come on this server, whatever was expected.
    single: bool,
}

impl RawMouse {
    /// Whether the movement `delta` counts. `twice`: the pointer is held on an X server.
    pub(crate) fn counts(&mut self, delta: (f64, f64), twice: bool) -> bool {
        if !twice || self.single {
            self.last = None;
            return true;
        }
        match self.last.take() {
            Some(last) if last == delta => {
                self.alone = self.alone.saturating_sub(1);
                false
            }
            before => {
                if before.is_some() {
                    self.alone += 4;
                    self.single = self.alone > SAYS_IT_ONCE;
                }
                self.last = Some(delta);
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sum(mouse: &mut RawMouse, events: impl IntoIterator<Item = (f64, f64)>, held: bool) -> f64 {
        events
            .into_iter()
            .filter(|&e| mouse.counts(e, held))
            .map(|(dx, _)| dx)
            .sum()
    }

    /// T03-116: a mouse moved by 3000 turned the camera by 6000 on Linux with X11.
    #[test]
    fn a_movement_an_x_server_tells_twice_counts_once() {
        let mut mouse = RawMouse::default();
        // A steady hand sends the same step again and again: each of them is one, not only the first.
        let steady = std::iter::repeat_n((30.0, 0.0), 200);
        assert_eq!(sum(&mut mouse, steady, true), 3000.0);
        let changing = (0..100).flat_map(|i| [(f64::from(i % 7), 1.0); 2]);
        let once: f64 = (0..100).map(|i| f64::from(i % 7)).sum();
        assert_eq!(sum(&mut mouse, changing, true), once);
    }

    #[test]
    fn a_free_pointer_and_other_systems_tell_it_once() {
        let mut mouse = RawMouse::default();
        let steady = std::iter::repeat_n((30.0, 0.0), 100);
        assert_eq!(sum(&mut mouse, steady.clone(), false), 3000.0);
        // Half a pair from before does not eat the first movement of the next hold.
        assert!(mouse.counts((1.0, 0.0), true));
        assert_eq!(sum(&mut mouse, steady.clone(), false), 3000.0);
        assert_eq!(
            sum(&mut mouse, steady.chain([(30.0, 0.0); 100]), true),
            3000.0
        );
    }

    /// The first movements after taking the pointer were sent before it and have no double; a game goes on for hours.
    #[test]
    fn taking_the_pointer_a_hundred_times_does_not_end_the_pairing() {
        let mut mouse = RawMouse::default();
        for _ in 0..100 {
            sum(&mut mouse, [(1.0, 0.0), (2.0, 0.0), (3.0, 0.0)], true);
            sum(&mut mouse, [(5.0, 5.0); 2], false);
            let pairs = (0..50).flat_map(|i| [(f64::from(i), 0.0); 2]);
            assert_eq!(sum(&mut mouse, pairs, true), 1225.0);
        }
    }

    /// Should a server say it once after all, the mouse is whole again after a few movements.
    #[test]
    fn a_server_that_tells_it_once_is_found_out() {
        let mut mouse = RawMouse::default();
        sum(&mut mouse, (0..60).map(|i| (f64::from(i % 5), 0.0)), true);
        let steady = std::iter::repeat_n((30.0, 0.0), 100);
        assert_eq!(sum(&mut mouse, steady, true), 3000.0);
    }
}
