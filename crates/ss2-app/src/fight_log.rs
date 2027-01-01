//! What a fight leaves in the log (T03-169). A report carries the log's end, and its short form no more than two dozen lines;
//! a line for every shot and every enemy that comes or goes left no room for anything else there (four fifths of a log of play).

/// What was said last of things that happen many times a second.
#[derive(Debug, Default)]
pub(crate) struct FightLog {
    /// The weapon the last shot of the right and of the left hand came from.
    fired: [Option<u16>; 2],
    /// How many characters and how many doors had no model.
    missing: Option<(usize, usize)>,
}

impl FightLog {
    /// A level begins: everything is said again.
    pub(crate) fn begin(&mut self) {
        *self = Self::default();
    }

    /// Whether a shot is worth a line: the first one of this weapon in this hand.
    pub(crate) fn fired(&mut self, left: bool, weapon: u16) -> bool {
        self.fired[usize::from(left)].replace(weapon) != Some(weapon)
    }

    /// Whether the models of the characters and doors of the moment are: others than before have none.
    pub(crate) fn bound(&mut self, characters: usize, doors: usize) -> bool {
        self.missing.replace((characters, doors)) != Some((characters, doors))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_trigger_says_one_line_and_a_change_of_weapon_another() {
        let mut log = FightLog::default();
        assert!(log.fired(false, 5) && log.fired(true, 5), "each hand");
        for _ in 0..1000 {
            assert!(!log.fired(false, 5) && !log.fired(true, 5));
        }
        assert!(log.fired(true, 7));
        assert!(!log.fired(false, 5), "the other hand goes on");
        log.begin();
        assert!(log.fired(false, 5));
    }

    #[test]
    fn enemies_that_come_and_go_say_nothing_as_long_as_they_have_models() {
        let mut log = FightLog::default();
        assert!(log.bound(0, 0), "once at the start");
        assert!(!log.bound(0, 0));
        assert!(log.bound(1, 0), "one without a model");
        assert!(!log.bound(1, 0));
    }
}
