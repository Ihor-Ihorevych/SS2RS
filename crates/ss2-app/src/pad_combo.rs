//! The combo weapons' button of a gamepad (T10-206). The original's switches the second weapon on and off, and choosing the
//! left hand's weapon has a key only. A pad has no button left for that, so this one does both: a tap switches as before,
//! and while it is held next and previous (the shoulder buttons) choose for the left hand. **Stand-in:** the original's pad cannot.

use std::time::Duration;

/// Held for so long the button chooses, and letting it go switches nothing (chosen).
const HOLD: Duration = Duration::from_millis(200);

/// Whether the button is down, and what it found.
#[derive(Debug, Default)]
pub(crate) struct PadCombo {
    /// Since when, and whether both hands were armed then.
    down: Option<(Duration, bool)>,
}

impl PadCombo {
    /// It went down at `now`. Whether to switch: on at once, off only once it is known for a tap.
    pub(crate) fn press(&mut self, now: Duration, both_armed: bool) -> bool {
        self.down = Some((now, both_armed));
        !both_armed
    }

    /// It came up at `now`. Whether to switch.
    pub(crate) fn release(&mut self, now: Duration) -> bool {
        self.down
            .take()
            .is_some_and(|(since, both_armed)| both_armed && now.saturating_sub(since) < HOLD)
    }

    /// Whether the left hand's weapon is being chosen at `now`; `held` is what the controls say of the button, which a
    /// pause let go of.
    pub(crate) fn chooses(&mut self, now: Duration, held: bool) -> bool {
        self.down = self.down.filter(|_| held);
        self.down
            .is_some_and(|(since, _)| now.saturating_sub(since) >= HOLD)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn a_tap_switches_the_second_weapon_on_and_off() {
        let mut combo = PadCombo::default();
        assert!(combo.press(at(1_000), false), "on with the press");
        assert!(!combo.chooses(at(1_050), true));
        assert!(!combo.release(at(1_100)), "and it stays on");
        assert!(!combo.press(at(2_000), true));
        assert!(combo.release(at(2_100)), "off with the end of the tap");
        assert!(!combo.release(at(2_200)), "once");
    }

    #[test]
    fn held_it_chooses_for_the_left_hand_and_switches_nothing_off() {
        for both_armed in [false, true] {
            let mut combo = PadCombo::default();
            assert_eq!(combo.press(at(1_000), both_armed), !both_armed);
            assert!(combo.chooses(at(1_300), true));
            assert!(!combo.release(at(1_400)));
            assert!(!combo.chooses(at(1_500), false));
        }
    }

    #[test]
    fn a_pause_lets_go_of_it() {
        let mut combo = PadCombo::default();
        combo.press(at(1_000), true);
        assert!(!combo.chooses(at(1_050), false));
        assert!(!combo.chooses(at(9_000), true));
        assert!(!combo.release(at(9_000)));
    }
}
