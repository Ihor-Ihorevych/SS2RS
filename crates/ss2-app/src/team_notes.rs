//! What a co-op player is told about the team (T09-775): a teammate's death, as a short list at the top left, and, on
//! a client, an extra life that the host gave the team.
//!
//! The place, the number of lines and their times are those of the original's death messages
//! (`CPlayerDeathHudElement`). **Stand-in:** the words; who killed whom is not sent.

use std::collections::BTreeMap;

use ss2_ui::{Color, DrawList, Rect, TextAlign, TextRun, Vec2};

/// The most lines at once.
const MAX_LINES: usize = 6;
/// How long a line stays, seconds, and how long it then takes to go.
const STAY: f32 = 3.0;
const FADE: f32 = 1.0;

/// The team as it was last seen, and the lines to show.
#[derive(Debug, Default)]
pub(crate) struct TeamNotes {
    alive: BTreeMap<u8, bool>,
    lines: Vec<(String, f32)>,
    lives: Option<u32>,
}

impl TeamNotes {
    /// Let `dt` seconds pass and look at the other players: `(seat, name, alive)`. A seat that was alive and is not
    /// gets a line; a seat seen for the first time gets none.
    pub(crate) fn update<'a>(
        &mut self,
        dt: f32,
        others: impl IntoIterator<Item = (u8, &'a str, bool)>,
    ) {
        for line in &mut self.lines {
            line.1 += dt;
        }
        self.lines.retain(|line| line.1 < STAY + FADE);
        for (seat, name, alive) in others {
            if self.alive.insert(seat, alive) == Some(true) && !alive {
                if self.lines.len() == MAX_LINES {
                    self.lines.remove(0);
                }
                self.lines.push((format!("{name} died"), 0.0));
            }
        }
    }

    /// Whether the player's lives, `lives`, went up by the one an extra life gives since the last call.
    pub(crate) fn extra_life(&mut self, lives: Option<u32>) -> bool {
        let before = std::mem::replace(&mut self.lives, lives);
        matches!((before, lives), (Some(a), Some(b)) if b == a + 1)
    }

    /// The lines, oldest first, with how strongly each shows.
    pub(crate) fn shown(&self) -> impl Iterator<Item = (&str, f32)> {
        self.lines
            .iter()
            .map(|(text, age)| (text.as_str(), ((STAY + FADE - age) / FADE).clamp(0.0, 1.0)))
    }

    /// Draws the lines over the picture at the original's place, (20, 130) of a 640 by 480 screen.
    pub(crate) fn draw(&self, list: &mut DrawList, area: Rect) {
        const SIZE: f32 = 30.0;
        for (i, (text, alpha)) in self.shown().enumerate() {
            list.texts.push(TextRun {
                pos: Vec2 {
                    x: area.x + area.h * 20.0 / 480.0,
                    y: area.y + area.h * 130.0 / 480.0 + i as f32 * SIZE * 1.2,
                },
                text: text.to_owned().into(),
                size: SIZE,
                color: Color([1.0, 1.0, 1.0, alpha]),
                align: TextAlign::Left,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_teammates_death_is_told_once_and_fades() {
        let mut notes = TeamNotes::default();
        // First sight, dead or alive: nothing to tell.
        notes.update(0.1, [(1, "Ann", true), (2, "Bob", false)]);
        assert_eq!(notes.shown().count(), 0);
        notes.update(0.1, [(1, "Ann", false), (2, "Bob", false)]);
        notes.update(0.1, [(1, "Ann", false)]);
        assert_eq!(notes.shown().collect::<Vec<_>>(), [("Ann died", 1.0)]);
        notes.update(3.4, []);
        assert!((notes.shown().next().unwrap().1 - 0.5).abs() < 0.01);
        notes.update(1.0, []);
        assert_eq!(notes.shown().count(), 0);
    }

    #[test]
    fn at_most_six_lines_stay_and_the_oldest_goes() {
        let mut notes = TeamNotes::default();
        for seat in 0..8u8 {
            notes.update(0.0, [(seat, "P", true)]);
            notes.update(0.0, [(seat, "P", false)]);
        }
        assert_eq!(notes.shown().count(), MAX_LINES);
    }

    #[test]
    fn only_one_life_more_is_an_extra_life() {
        let mut notes = TeamNotes::default();
        assert!(!notes.extra_life(Some(3)));
        assert!(notes.extra_life(Some(4)));
        assert!(!notes.extra_life(Some(3)));
        // A new set of lives after a restart is none.
        assert!(!notes.extra_life(Some(0)));
        assert!(!notes.extra_life(Some(3)));
        assert!(!notes.extra_life(None));
    }
}
