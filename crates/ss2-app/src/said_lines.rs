//! The lines of a conversation that are still to be said (T09-875), kept so that a save can say them again.
//!
//! A script's `SayNetricsa` and its kin put a line into the HUD's queue, which shows one line at a time for its stay,
//! and the voice is played with it. The HUD's queue is the app's own and a load starts with none, so a game saved in
//! the middle of a briefing came back without the rest of it. This mirrors the queue (the same stay, the same limit),
//! and a save holds what is in it: the line on show and those waiting.
//!
//! **Stand-in:** a loaded game says the line that was on from its beginning, not from where its voice had come to.

use std::collections::VecDeque;

use ss2_game::entities::ScriptMessage;
use ss2_ui::hud::messages::{DEFAULT_STAY, MAX_QUEUED};

/// The lines said and not over, the first being on show.
#[derive(Debug, Default)]
pub(crate) struct SaidLines {
    lines: VecDeque<ScriptMessage>,
    /// Seconds the first has been on show.
    age: f32,
}

impl SaidLines {
    /// A line the HUD was given.
    pub(crate) fn say(&mut self, line: &ScriptMessage) {
        // The HUD keeps the line on show and eight waiting; beyond that the oldest waiting is dropped.
        if self.lines.len() > MAX_QUEUED {
            self.lines.remove(1);
        }
        self.lines.push_back(line.clone());
    }

    /// `dt` seconds have gone by.
    pub(crate) fn step(&mut self, dt: f32) {
        self.age += dt.max(0.0);
        while let Some(first) = self.lines.front() {
            let stay = if first.stay.is_finite() && first.stay > 0.0 {
                first.stay
            } else {
                DEFAULT_STAY
            };
            if self.age < stay {
                break;
            }
            self.age -= stay;
            self.lines.pop_front();
        }
        if self.lines.is_empty() {
            self.age = 0.0;
        }
    }

    /// The conversation is over (`ClearConversation`, a death, a level that ends).
    pub(crate) fn clear(&mut self) {
        self.lines.clear();
        self.age = 0.0;
    }

    /// What a save holds: the lines not over yet, in order.
    pub(crate) fn open(&self) -> Vec<ScriptMessage> {
        self.lines.iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_game::entities::Speaker;
    use ss2_sim::EntityId;

    fn line(text: &str, stay: f32) -> ScriptMessage {
        ScriptMessage {
            player: EntityId::from_u64(0),
            speaker: Speaker::Netricsa,
            sound: Some(format!("{text}.wav")),
            text: text.to_string(),
            stay,
            jingle: None,
            clear: false,
            puppet: None,
        }
    }

    fn texts(said: &SaidLines) -> Vec<String> {
        said.open().into_iter().map(|l| l.text).collect()
    }

    #[test]
    fn the_lines_not_over_are_the_one_on_show_and_those_waiting() {
        let mut said = SaidLines::default();
        said.say(&line("a", 3.0));
        said.say(&line("b", 2.0));
        said.say(&line("c", 0.0));
        said.step(1.0);
        assert_eq!(texts(&said), ["a", "b", "c"]);
        said.step(2.5);
        assert_eq!(
            texts(&said),
            ["b", "c"],
            "the first is over, the second has run half a second"
        );
        said.step(1.6);
        assert_eq!(texts(&said), ["c"]);
        // A line without a stay stays as long as the HUD's.
        said.step(DEFAULT_STAY - 0.2);
        assert_eq!(texts(&said), ["c"]);
        said.step(0.2);
        assert!(said.open().is_empty());
    }

    #[test]
    fn a_conversation_that_is_cleared_is_not_said_again() {
        let mut said = SaidLines::default();
        said.say(&line("a", 3.0));
        said.step(1.0);
        said.clear();
        assert!(said.open().is_empty());
        said.say(&line("b", 3.0));
        said.step(2.9);
        assert_eq!(
            texts(&said),
            ["b"],
            "the new line starts from its own beginning"
        );
    }

    #[test]
    fn no_more_lines_are_kept_than_the_hud_queues() {
        let mut said = SaidLines::default();
        for i in 0..20 {
            said.say(&line(&i.to_string(), 5.0));
        }
        assert!(said.open().len() <= MAX_QUEUED + 1);
        assert_eq!(texts(&said).last().map(String::as_str), Some("19"));
    }
}
