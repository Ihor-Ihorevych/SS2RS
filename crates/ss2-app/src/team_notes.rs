//! What a co-op player is told about the team (T09-775): each player's death, as a short list at the top left, and, on
//! a client, an extra life that the host gave the team.
//!
//! The place, the number of lines and their times are those of the original's death messages
//! (`CPlayerDeathHudElement`), and the words are its notifications' (T10-077), which the original shows in a deathmatch
//! only. **Stand-in:** an enemy's kill has no words there, so it reads as a death by a killer area does, without the
//! enemy's name; the weapon of another player's kill is not told.

use std::collections::BTreeMap;

use ss2_game::coop::PlayerSlot;
use ss2_game::play::DeathCause;
use ss2_ui::l10n::StringTable;
use ss2_ui::{Color, DrawList, Rect, TextAlign, TextRun, Vec2};

/// Where the first line stands, in the HUD's 640 by 480 units: right of the power-up bars (they end at about 115) and the
/// "Saving..." text (about 170), at the height where the stack begins.
const LEFT: f32 = 176.0;
const TOP: f32 = 100.0;
/// The most lines at once.
const MAX_LINES: usize = 6;
/// How long a line stays, seconds, and how long it then takes to go.
const STAY: f32 = 3.0;
const FADE: f32 = 1.0;

/// The line for the death of the player in `slot` of `cause`; `name` gives a seat's name.
pub(crate) fn death_line<'a>(
    strings: &StringTable,
    slot: PlayerSlot,
    cause: DeathCause,
    name: impl Fn(PlayerSlot) -> Option<&'a str>,
) -> String {
    let named = |s: PlayerSlot| {
        name(s).map_or_else(
            || format!("Player {}", u16::from(s.0) + 1),
            ToOwned::to_owned,
        )
    };
    let (text, who, whom) = match cause {
        DeathCause::Other => ("PlayerKilled=%1 got himself killed.", slot, None),
        DeathCause::Own => ("PlayerKilledSelf=%1 killed himself.", slot, None),
        DeathCause::Abyss => ("FellIntoAbyss=%1 fell into the abyss.", slot, None),
        DeathCause::Fall => ("PlayerHitTheground=%1 hit the ground too hard.", slot, None),
        DeathCause::Cold => ("PlayerFroze=%1 froze to death.", slot, None),
        DeathCause::Player(killer) => ("PlayerKilledNoWeapon=%1 killed %2", killer, Some(slot)),
    };
    notice(
        strings,
        text,
        &named(who),
        &whom.map(named).unwrap_or_default(),
    )
}

/// The original's notification `text` (its key and its English words) with `one` and `two` in their places.
fn notice(strings: &StringTable, text: &str, one: &str, two: &str) -> String {
    let text = strings
        .translate(&format!("ETRSGameNotification.{text}"))
        .into_owned();
    // A name may hold a "%2" of its own: the text is cut at its places first.
    let mut out = String::new();
    for (i, part) in text.trim().split("%1").enumerate() {
        if i > 0 {
            out.push_str(one);
        }
        for (j, part) in part.split("%2").enumerate() {
            if j > 0 {
                out.push_str(two);
            }
            out.push_str(part);
        }
    }
    out
}

/// Who plays, to tell who joined and who left (T10-041): the original writes both into the chat.
#[derive(Debug, Default)]
pub(crate) struct Roll(Option<BTreeMap<u8, String>>);

impl Roll {
    /// The lines for what changed since the last call. The first team seen is no news, and neither is a level change:
    /// `None` (the host has not told yet) keeps the last one.
    pub(crate) fn update(
        &mut self,
        strings: &StringTable,
        team: Option<BTreeMap<u8, String>>,
    ) -> Vec<String> {
        let Some(team) = team else {
            return Vec::new();
        };
        let Some(before) = self.0.replace(team) else {
            return Vec::new();
        };
        let now = self.0.as_ref().expect("just put there");
        let gone = before.iter().filter(|(s, n)| now.get(s) != Some(n));
        let new = now.iter().filter(|(s, n)| before.get(s) != Some(n));
        gone.map(|(_, n)| ("PlayerLeft=%1 has left the game.", n))
            .chain(new.map(|(_, n)| ("PlayerJoined=%1 has joined the game.", n)))
            .map(|(text, name)| notice(strings, text, name, ""))
            .collect()
    }
}

/// The team as it was last seen, and the lines to show.
#[derive(Debug, Default)]
pub(crate) struct TeamNotes {
    alive: BTreeMap<u8, bool>,
    lines: Vec<(String, f32)>,
    lives: Option<u32>,
}

impl TeamNotes {
    /// Let `dt` seconds pass and look at the players: `(seat, alive)`. Gives the seats that were alive and are not; a
    /// seat seen for the first time is none.
    pub(crate) fn update(
        &mut self,
        dt: f32,
        seats: impl IntoIterator<Item = (PlayerSlot, bool)>,
    ) -> Vec<PlayerSlot> {
        for line in &mut self.lines {
            line.1 += dt;
        }
        self.lines.retain(|line| line.1 < STAY + FADE);
        seats
            .into_iter()
            .filter(|&(seat, alive)| self.alive.insert(seat.0, alive) == Some(true) && !alive)
            .map(|(seat, _)| seat)
            .collect()
    }

    /// Shows `line`; the oldest gives way when there are too many.
    pub(crate) fn tell(&mut self, line: String) {
        if self.lines.len() == MAX_LINES {
            self.lines.remove(0);
        }
        self.lines.push((line, 0.0));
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

    /// Draws the lines over the picture, in `area`, the part of the window the system leaves clear (not under a phone's cut-out).
    /// **Stand-in:** the original's place is (20, 130) of a 640 by 480 screen, but there the power-up stack, which starts at
    /// (4, 100) and grows down, lies under the lines: they stand to the right of its bars and the "Saving..." text, at (176, 100).
    /// Never above `top`, where the chat ends on a phone ([`crate::chat::Chat::clear_below`], T10-210).
    pub(crate) fn draw(&self, list: &mut DrawList, area: Rect, top: f32) {
        const SIZE: f32 = 30.0;
        let top = top.max(area.y + area.h * TOP / 480.0);
        for (i, (text, alpha)) in self.shown().enumerate() {
            list.texts.push(TextRun {
                pos: Vec2 {
                    x: area.x + area.h * LEFT / 480.0,
                    y: top + i as f32 * SIZE * 1.2,
                },
                text: text.to_owned().into(),
                size: SIZE,
                color: Color([1.0, 1.0, 1.0, alpha]),
                align: TextAlign::Left,
                wrap: None,
                spans: Vec::new(),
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
        let (ann, bob) = (PlayerSlot(1), PlayerSlot(2));
        // First sight, dead or alive: nothing to tell.
        assert!(notes.update(0.1, [(ann, true), (bob, false)]).is_empty());
        assert_eq!(notes.update(0.1, [(ann, false), (bob, false)]), [ann]);
        assert!(notes.update(0.1, [(ann, false)]).is_empty());
        notes.tell("Ann died".into());
        notes.update(0.1, []);
        assert_eq!(notes.shown().collect::<Vec<_>>(), [("Ann died", 1.0)]);
        notes.update(3.4, []);
        assert!((notes.shown().next().unwrap().1 - 0.5).abs() < 0.01);
        notes.update(1.0, []);
        assert_eq!(notes.shown().count(), 0);
    }

    #[test]
    fn the_lines_stand_in_the_clear_area_and_right_of_the_power_up_column() {
        let mut notes = TeamNotes::default();
        notes.tell("Ann died".into());
        let draw = |area: Rect| {
            let mut list = DrawList::default();
            notes.draw(&mut list, area, 0.0);
            list.texts[0].pos
        };
        let whole = Rect {
            x: 0.0,
            y: 0.0,
            w: 1920.0,
            h: 1080.0,
        };
        // A cut-out takes 200 units at the left: the line moves with the area it is given.
        let cut = Rect {
            x: 200.0,
            w: 1720.0,
            ..whole
        };
        assert_eq!(draw(cut).x - draw(whole).x, 200.0);
        // The power-up bars end at about 115 of 640 units: 115/480 of the height.
        assert!(draw(whole).x > 1080.0 * 115.0 / 480.0, "clear of the bars");
    }

    #[test]
    fn at_most_six_lines_stay_and_the_oldest_goes() {
        let mut notes = TeamNotes::default();
        for i in 0..8 {
            notes.tell(i.to_string());
        }
        assert_eq!(notes.shown().count(), MAX_LINES);
        assert_eq!(notes.shown().next(), Some(("2", 1.0)));
    }

    #[test]
    fn a_death_is_told_in_the_originals_words() {
        let strings = StringTable::new();
        let line = |cause| {
            death_line(&strings, PlayerSlot(1), cause, |s| match s.0 {
                0 => Some("%2 Sam"),
                1 => Some("Ann"),
                _ => None,
            })
        };
        assert_eq!(line(DeathCause::Other), "Ann got himself killed.");
        assert_eq!(line(DeathCause::Abyss), "Ann fell into the abyss.");
        assert_eq!(line(DeathCause::Player(PlayerSlot(0))), "%2 Sam killed Ann");
        assert_eq!(
            line(DeathCause::Player(PlayerSlot(5))),
            "Player 6 killed Ann"
        );
    }

    #[test]
    fn who_joins_and_who_leaves_is_told_once() {
        let strings = StringTable::new();
        let team =
            |names: &[(u8, &str)]| Some(names.iter().map(|(s, n)| (*s, (*n).into())).collect());
        let mut roll = Roll::default();
        assert!(roll.update(&strings, None).is_empty());
        assert!(roll.update(&strings, team(&[(0, "Sam")])).is_empty());
        let two = [(0, "Sam"), (1, "Ann")];
        assert_eq!(
            roll.update(&strings, team(&two)),
            ["Ann has joined the game."]
        );
        // The next level: nothing is known for a while, then the same team.
        assert!(roll.update(&strings, None).is_empty());
        assert!(roll.update(&strings, team(&two)).is_empty());
        assert_eq!(
            roll.update(&strings, team(&[(0, "Sam"), (1, "Bob")])),
            ["Ann has left the game.", "Bob has joined the game."]
        );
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
