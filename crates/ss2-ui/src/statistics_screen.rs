//! The statistics screen at a level's end (T10-020b): the original's `CMSStatistics`, the
//! captions, rows and columns of its layout file on its 640 x 480 page. **Chosen:** how the text
//! sits in them (the captions' and numbers' alignment, the two totals of the bonus column moved
//! so that they stay clear of the medal), the sizes and the font.
//!
//! The medal and its caption stand where the layout has them, and "YOU CHEATED!" in place of the
//! medal; the original look is drawn by [`crate::menu_skin::MenuSkin::draw_statistics`] from
//! [`StatisticsScreen::lines`], in the layout's three fonts at their scales.
//!
//! The level's own numbers stand at once; the five bonuses then count up one after the other,
//! the total bonus and the total score with them. "Continue" (the accept or back keys, or a
//! press on it) leaves at any time.

use std::borrow::Cow;

use ss2_core::input::NavInput;

use crate::draw::{Color, DrawList, Picture, TextAlign, TextRun};
use crate::geometry::{CANVAS_H, CANVAS_W, Rect, Vec2};
use crate::menu::UiInput;
use crate::menu_skin::MenuImage;

/// The sounds the screen asks for (`Sounds/Menu`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatisticsSound {
    /// `Score_Count`: loops while a counter is rising.
    Count,
    /// `Score_Count_End`: once when a counter has reached its value.
    CountEnd,
    /// `Score_Zero`: once when a bonus is nothing.
    Zero,
}

impl StatisticsSound {
    /// All of them.
    pub const ALL: [StatisticsSound; 3] = [
        StatisticsSound::Count,
        StatisticsSound::CountEnd,
        StatisticsSound::Zero,
    ];
}

/// The counting steps a second.
const STEPS_PER_SECOND: f32 = 60.0;
/// A counter counts up in this many steps.
const STEPS_PER_COUNTER: u32 = 60;
/// How long a bonus of nothing holds the count.
const NOTHING_SECONDS: f32 = 0.5;

/// Canvas units in one of the page's, down and across (the page is stretched to the canvas, as the other
/// screens of the menus' look are; pictures keep their shape).
const SCALE: f32 = CANVAS_H / 480.0;
const SX: f32 = CANVAS_W / 640.0;

const TEXT_SIZE: f32 = 40.0;
const BONUS_CAPTION_SIZE: f32 = 24.0;
const TITLE_SIZE: f32 = 56.0;
const CAPTION: Color = Color([1.0, 1.0, 1.0, 1.0]);
const VALUE: Color = Color([0.79, 0.80, 1.0, 1.0]);

/// The game's logo on the page: `SeriousSam2Logo`, its place and size.
const LOGO: [f32; 4] = [370.0, 15.0, 225.0, 75.0];
/// "MEDAL:" and "YOU CHEATED!": where each starts on the page.
const MEDAL_CAPTION: [f32; 2] = [520.0, 368.0];
const CHEATED: [f32; 2] = [482.0, 347.0];
/// A stand-in: the layout's colour for the cheat notice is not decoded.
const CHEATED_COLOR: Color = Color([1.0, 0.25, 0.2, 1.0]);

/// The button's place on the page.
const CONTINUE: [f32; 4] = [460.0, 408.0, 132.0, 32.0];

/// The medals a level can earn (`Menu/*_medal`), best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Medal {
    /// `serious_medal`.
    Serious,
    /// `gold_medal`.
    Gold,
    /// `silver_medal`.
    Silver,
    /// `bronze_medal`.
    Bronze,
}

impl Medal {
    /// All of them, best first.
    pub const ALL: [Medal; 4] = [Medal::Serious, Medal::Gold, Medal::Silver, Medal::Bronze];

    /// The texture's name in `Textures/Menu`.
    #[must_use]
    pub fn texture(self) -> &'static str {
        match self {
            Medal::Serious => "serious_medal",
            Medal::Gold => "gold_medal",
            Medal::Silver => "silver_medal",
            Medal::Bronze => "bronze_medal",
        }
    }
}

/// The fonts of the screen's layout (names of `Databases/MenuLayout.rsc`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatisticsFont {
    /// `SeriousZurich`: the caption, the row captions, the medal's caption and the total score.
    Zurich,
    /// `SeriousZurichSmall`: the bonus column's captions and "YOU CHEATED!".
    ZurichSmall,
    /// `SeriousVerdanaLarge`: the numbers.
    VerdanaLarge,
    /// The same, smaller: the numbers of each player in a co-op game (T10-077; not in the original's layout).
    VerdanaSmall,
}

/// One line of the screen on its 640 x 480 page.
#[derive(Clone, Debug, PartialEq)]
pub struct StatisticsLine {
    /// Where it is anchored, page units; `y` is the top of the line.
    pub x: f32,
    /// See `x`.
    pub y: f32,
    /// The font.
    pub font: StatisticsFont,
    /// How `x` anchors it.
    pub align: TextAlign,
    /// The colour.
    pub color: Color,
    /// The text.
    pub text: Cow<'static, str>,
    /// The size the placeholder look gives it, canvas units.
    size: f32,
}

impl StatisticsLine {
    /// The widest the line may be, page units (T10-217): the players' block ends before the captions, the cheat notice at
    /// the page's edge. The other lines have room for every language.
    #[must_use]
    pub(crate) fn room(&self) -> f32 {
        const GAP: f32 = 8.0;
        match (self.font, self.align) {
            (StatisticsFont::VerdanaLarge | StatisticsFont::VerdanaSmall, TextAlign::Left) => {
                TEAM_CAPTION_X - GAP - self.x
            }
            (StatisticsFont::ZurichSmall, TextAlign::Left) => 640.0 - GAP - self.x,
            _ => 640.0,
        }
    }
}

/// Where the captions of a co-op level's statistics start, page units: the players' block is left of them.
const TEAM_CAPTION_X: f32 = 200.0;

/// The medal's picture on the page: left, top, width, height.
pub const MEDAL: [f32; 4] = [495.0, 330.0, 64.0, 64.0];

/// What the screen shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Statistics {
    /// The level's score.
    pub score: i64,
    /// The difficulty's name, as shown.
    pub difficulty: &'static str,
    /// Enemies killed.
    pub kills: u32,
    /// Enemies the level has: the second number of the kills line.
    pub kills_total: u32,
    /// Secrets found.
    pub secrets: u32,
    /// Secrets the level has.
    pub secrets_total: u32,
    /// Lives left; `None` leaves the lives and their bonus out.
    pub lives: Option<u32>,
    /// Seconds played.
    pub playing_seconds: u32,
    /// The estimated time, seconds.
    pub par_seconds: u32,
    /// The difficulty, kills, secrets, lives and time bonuses, in the order they count.
    pub bonuses: [u32; 5],
    /// The medal earned. The original never computes one (`chapter-restore-players.md` section 5), so the
    /// game gives `None`.
    pub medal: Option<Medal>,
    /// Whether a cheat was used: "YOU CHEATED!" stands in place of the medal.
    pub cheated: bool,
}

/// What one player of a co-op game did in the level (T10-077).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsPlayer {
    /// The name.
    pub name: String,
    /// The score of the kills.
    pub score: i64,
    /// Enemies killed.
    pub kills: u32,
    /// Times this player died.
    pub deaths: u32,
    /// The player at this screen.
    pub local: bool,
}

/// Where the players' block starts on the page, how far apart they are and how far under a name its numbers stand. The
/// original's page has no such block: its place, the free left side, is chosen.
const PLAYERS: [f32; 2] = [14.0, 164.0];
const PLAYER_STEP: f32 = 27.0;
const PLAYER_NUMBERS: f32 = 14.0;
/// Where the block ends at the latest: a full game starts higher.
const PLAYERS_END: f32 = 362.0;
/// The most players listed and the longest name.
const MAX_PLAYERS: usize = 8;
const MAX_NAME: usize = 24;
/// The colour of the own name.
const OWN: Color = Color([1.0, 0.95, 0.6, 1.0]);

/// T09-913: seconds from the screen's appearing in which no key, button or click leaves it: a key held or mashed as the level
/// ended (the fire key, a jump) would otherwise skip the whole screen unread.
pub const GRACE: f32 = 0.5;

/// The screen.
#[derive(Clone, Debug)]
pub struct StatisticsScreen {
    stats: Statistics,
    players: Vec<StatisticsPlayer>,
    /// This player is done reading and the host is not.
    waiting: bool,
    counted: [u32; 5],
    /// The counter at work and the steps it has had.
    at: (usize, u32),
    /// Time not yet made into a step.
    owed: f32,
    pressed: bool,
    /// Seconds the screen has been up ([`GRACE`]).
    age: f32,
    /// Whether a counter is rising.
    rising: bool,
    /// The one-shot sounds not yet taken.
    sounds: Vec<StatisticsSound>,
}

fn page_rect([x, y, w, h]: [f32; 4]) -> Rect {
    Rect {
        x: x * SX,
        y: y * SCALE,
        w: w * SX,
        h: h * SCALE,
    }
}

pub(crate) fn button() -> Rect {
    crate::finger::taller(page_rect(CONTINUE))
}

/// The "back" entry of the bar, which leaves like "continue".
fn back() -> Rect {
    crate::side_actions::bar_back(crate::side_actions::BAR_LEFT)
}

impl StatisticsScreen {
    /// The screen for `stats`, nothing counted yet.
    #[must_use]
    pub fn new(stats: Statistics) -> Self {
        Self {
            stats,
            players: Vec::new(),
            waiting: false,
            counted: [0; 5],
            at: (0, 0),
            owed: 0.0,
            pressed: false,
            age: 0.0,
            rising: false,
            sounds: Vec::new(),
        }
    }

    /// The same screen with a block of what each player did (a co-op game).
    #[must_use]
    pub fn with_players(mut self, players: Vec<StatisticsPlayer>) -> Self {
        self.players = players;
        self
    }

    /// The player is done and waits for the host to go on: from here only "back" leaves, and it leaves the game.
    pub fn wait_for_host(&mut self) {
        self.waiting = true;
        self.pressed = false;
    }

    /// Whether the player waits for the host ([`Self::wait_for_host`]).
    #[must_use]
    pub fn waiting(&self) -> bool {
        self.waiting
    }

    /// What the button bar says at the left and at the right.
    #[must_use]
    pub fn bar(&self) -> [&'static str; 2] {
        if self.waiting {
            ["leave the game", "waiting for the host..."]
        } else {
            ["back", "continue"]
        }
    }

    /// The bonuses as far as they have counted.
    #[must_use]
    pub fn counted(&self) -> [u32; 5] {
        self.counted
    }

    /// Whether a counter is rising: the counting loop plays while it is.
    #[must_use]
    pub fn counting(&self) -> bool {
        self.rising
    }

    /// The one-shot sounds made since the last call, in order.
    pub fn take_sounds(&mut self) -> Vec<StatisticsSound> {
        std::mem::take(&mut self.sounds)
    }

    /// Count on by `dt` seconds.
    pub fn update(&mut self, dt: f32) {
        self.age += dt.max(0.0);
        self.owed += dt.clamp(0.0, 1.0) * STEPS_PER_SECOND;
        while self.owed >= 1.0 {
            self.owed -= 1.0;
            self.step();
        }
    }

    fn step(&mut self) {
        let (mut counter, steps) = self.at;
        let Some(&target) = self.stats.bonuses.get(counter) else {
            return;
        };
        let steps = steps + 1;
        // The lives' counter is not there in a game without lives.
        let skipped = counter == 3 && self.stats.lives.is_none();
        self.rising = false;
        let done = if skipped {
            true
        } else if target == 0 {
            if steps == 1 {
                self.sounds.push(StatisticsSound::Zero);
            }
            steps as f32 >= NOTHING_SECONDS * STEPS_PER_SECOND
        } else {
            let by = target.div_ceil(STEPS_PER_COUNTER);
            self.counted[counter] = self.counted[counter].saturating_add(by).min(target);
            let reached = self.counted[counter] == target;
            self.rising = !reached;
            if reached {
                self.sounds.push(StatisticsSound::CountEnd);
            }
            reached
        };
        if done {
            counter += 1;
        }
        self.at = (counter, if done { 0 } else { steps });
    }

    /// Feed an input; `true` when the player leaves the screen.
    pub fn handle(&mut self, input: UiInput) -> bool {
        let on = |p| back().contains(p) || !self.waiting && button().contains(p);
        // T09-913: nothing leaves in the first moments; a click that began in them does not count when it ends later.
        let settled = self.age >= GRACE;
        match input {
            // T03-146: a guest waiting for the host leaves the game by Back; with a finger the system's Back swipe is that too,
            // and a thumb that drifts in from the edge must not throw the player out: the "leave the game" button is there.
            UiInput::Nav(NavInput::Back) => settled && !(self.waiting && crate::finger::on()),
            UiInput::Nav(NavInput::Activate) => settled && !self.waiting,
            UiInput::PointerPressed(p) => {
                self.pressed = settled && on(p);
                false
            }
            UiInput::PointerReleased(p) => {
                let here = on(p);
                std::mem::take(&mut self.pressed) && here
            }
            _ => false,
        }
    }

    /// The medal on show: none when a cheat was used.
    #[must_use]
    pub fn medal(&self) -> Option<Medal> {
        self.stats.medal.filter(|_| !self.stats.cheated)
    }

    /// Every line of text, in the order they are drawn, on the 640 x 480 page.
    #[must_use]
    pub fn lines(&self) -> Vec<StatisticsLine> {
        use StatisticsFont::{VerdanaLarge, VerdanaSmall, Zurich, ZurichSmall};
        let mut out = Vec::with_capacity(32);
        let mut line = |x: f32, y: f32, font, size: f32, color, align, text: Cow<'static, str>| {
            out.push(StatisticsLine {
                x,
                y,
                font,
                align,
                color,
                text,
                size,
            });
        };
        let (left, right) = (TextAlign::Left, TextAlign::Right);
        let s = &self.stats;
        let bonus: u32 = self.counted.iter().fold(0, |sum, &n| sum.saturating_add(n));
        // The gadgets of `CMSStatistics` are given by their middle: a caption's left edge is its position less half its width (256 for the captions, so 72
        // for the 200 of the layout) and a number ends at its position plus half its width, and a line's top is half its height above its position.
        // A co-op level keeps the arrangement T10-077 made room for its list of players in (everything further right), which is not the original's.
        let team = !self.players.is_empty();
        let (title, caption_x, value_x, total_x) = if team {
            ((232.0, 82.5), TEAM_CAPTION_X, 506.0, 505.0)
        } else {
            ((54.5, 70.5), 72.0, 378.0, 377.0)
        };
        let row_top = if team { 0.0 } else { -16.0 };
        line(
            title.0,
            title.1,
            Zurich,
            TITLE_SIZE,
            CAPTION,
            left,
            "STATISTICS".into(),
        );

        let mut row = |y: f32, caption: &'static str, value: String| {
            let y = y + row_top;
            line(
                caption_x,
                y,
                Zurich,
                TEXT_SIZE,
                CAPTION,
                left,
                caption.into(),
            );
            line(
                value_x,
                y,
                VerdanaLarge,
                TEXT_SIZE,
                VALUE,
                right,
                value.into(),
            );
        };
        row(160.0, "SCORE:", s.score.to_string());
        row(183.0, "DIFFICULTY:", s.difficulty.to_string());
        row(206.0, "KILLS:", format!("{}/{}", s.kills, s.kills_total));
        row(
            229.0,
            "SECRETS:",
            format!("{}/{}", s.secrets, s.secrets_total),
        );
        if let Some(lives) = s.lives {
            row(251.0, "LIVES:", lives.to_string());
        }
        row(275.0, "PLAYTIME:", hms(s.playing_seconds));
        row(300.0, "EST. TIME:", hms(s.par_seconds));
        // The total score is in the caption's own font.
        let y = 385.0 + row_top;
        let text = "TOTAL SCORE:".into();
        line(caption_x, y, Zurich, TEXT_SIZE, CAPTION, left, text);
        let total = (s.score + i64::from(bonus)).to_string();
        line(total_x, y, Zurich, TEXT_SIZE, VALUE, right, total.into());

        // The bonuses in a column of their own, ending at 545 (620 when there are players).
        let (bonus_x, total_y) = if team { (620.0, 331.0) } else { (545.0, 308.0) };
        let shown = [183.0, 206.0, 229.0, 251.0, 300.0];
        for (i, (y, n)) in shown.into_iter().zip(self.counted).enumerate() {
            if i != 3 || s.lives.is_some() {
                let text = n.to_string().into();
                let y = y + row_top;
                line(bonus_x, y, VerdanaLarge, TEXT_SIZE, VALUE, right, text);
            }
        }
        let text = bonus.to_string().into();
        line(
            bonus_x,
            total_y,
            VerdanaLarge,
            TEXT_SIZE,
            VALUE,
            right,
            text,
        );
        let size = BONUS_CAPTION_SIZE;
        if team {
            for (y, caption) in [
                (164.0, "BONUSES:"),
                (278.0, "TIME BONUS:"),
                (320.0, "TOTAL BONUS:"),
            ] {
                line(620.0, y, ZurichSmall, size, CAPTION, right, caption.into());
            }
        } else {
            for (y, caption) in [
                (148.0, "BONUSES:"),
                (264.0, "TIME BONUS:"),
                (311.0, "TOTAL BONUS:"),
            ] {
                line(392.0, y, ZurichSmall, size, CAPTION, left, caption.into());
            }
        }
        // T10-077: what each player did.
        for (i, p) in self.players.iter().take(MAX_PLAYERS).enumerate() {
            let [x, top] = PLAYERS;
            let shown = self.players.len().min(MAX_PLAYERS) as f32;
            let y = top.min(PLAYERS_END - shown * PLAYER_STEP) + i as f32 * PLAYER_STEP;
            let name: String = p.name.chars().take(MAX_NAME).collect();
            let color = if p.local { OWN } else { CAPTION };
            line(x, y, VerdanaLarge, TEXT_SIZE, color, left, name.into());
            let numbers = format!(
                "score {}   kills {}   deaths {}",
                p.score, p.kills, p.deaths
            );
            let (y, size) = (y + PLAYER_NUMBERS, BONUS_CAPTION_SIZE);
            line(x, y, VerdanaSmall, size, VALUE, left, numbers.into());
        }
        // The medal's caption and the cheat notice stand left of the medal's place (left edges 392 and 392.5, tops 352 and 337).
        let (medal_at, cheated_at) = if team {
            (MEDAL_CAPTION, CHEATED)
        } else {
            ([392.0, 352.0], [392.5, 337.0])
        };
        if s.cheated {
            let (x, y) = (cheated_at[0], cheated_at[1]);
            let text = "YOU CHEATED!".into();
            line(
                x,
                y,
                ZurichSmall,
                BONUS_CAPTION_SIZE,
                CHEATED_COLOR,
                left,
                text,
            );
        } else if self.medal().is_some() {
            let (x, y) = (medal_at[0], medal_at[1]);
            line(x, y, Zurich, TEXT_SIZE, CAPTION, left, "MEDAL:".into());
        }
        out
    }

    /// Draw over the whole canvas, in the placeholder look (one font, no button bar). The original's
    /// look is drawn from [`Self::lines`] by the menus' skin.
    pub fn draw(&self, list: &mut DrawList) {
        let [x, y, w, h] = LOGO;
        list.pictures.push(Picture {
            image: MenuImage::Logo,
            rect: Rect {
                x: (x + w / 2.0) * SX - w * SCALE / 2.0,
                y: y * SCALE,
                w: w * SCALE,
                h: h * SCALE,
            },
            tint: Color([1.0; 4]),
        });
        if let Some(medal) = self.medal() {
            let [x, y, w, h] = MEDAL;
            list.pictures.push(Picture {
                image: MenuImage::Medal(medal),
                rect: Rect {
                    x: (x + w / 2.0) * SX - w * SCALE / 2.0,
                    y: y * SCALE,
                    w: w * SCALE,
                    h: h * SCALE,
                },
                tint: Color([1.0; 4]),
            });
        }
        // The captions are in the menus' title font, the rest in the small one.
        for line in self.lines() {
            let run = TextRun {
                pos: Vec2 {
                    x: line.x * SX,
                    y: line.y * SCALE,
                },
                text: line.text,
                size: line.size,
                color: line.color,
                align: line.align,
                wrap: None,
                spans: Vec::new(),
            };
            if matches!(
                line.font,
                StatisticsFont::VerdanaLarge | StatisticsFont::VerdanaSmall
            ) {
                list.texts.push(run);
            } else {
                list.titles.push(run);
            }
        }
        list.texts.push(TextRun {
            pos: Vec2 {
                x: 591.5 * SX,
                y: 412.0 * SCALE,
            },
            text: self.bar()[1].to_uppercase().into(),
            size: TEXT_SIZE,
            color: VALUE,
            align: TextAlign::Right,
            wrap: None,
            spans: Vec::new(),
        });
    }
}

/// `hh:mm:ss`.
fn hms(seconds: u32) -> String {
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// T10-077: a joined player who is done waits for the host; only "back" goes on from there, out of the game.
    #[test]
    fn waiting_for_the_host_leaves_only_back() {
        let mut screen = StatisticsScreen::new(stats(None));
        screen.update(GRACE);
        assert_eq!(screen.bar(), ["back", "continue"]);
        assert!(screen.handle(UiInput::Nav(NavInput::Activate)));
        screen.wait_for_host();
        assert!(screen.waiting());
        assert!(!screen.handle(UiInput::Nav(NavInput::Activate)));
        for (rect, leaves) in [(button(), false), (back(), true)] {
            let p = Vec2 {
                x: rect.x + 1.0,
                y: rect.y + 1.0,
            };
            screen.handle(UiInput::PointerPressed(p));
            assert_eq!(screen.handle(UiInput::PointerReleased(p)), leaves);
        }
        assert!(screen.handle(UiInput::Nav(NavInput::Back)));
    }

    /// T03-146: with a finger the Back swipe does not take a guest out of the game while it waits for the host; the button does.
    #[test]
    fn a_back_swipe_does_not_throw_a_waiting_guest_out_but_the_button_does() {
        let mut screen = StatisticsScreen::new(stats(None));
        screen.update(GRACE);
        screen.wait_for_host();
        crate::finger::with_press(Some(110.0), || {
            assert!(!screen.handle(UiInput::Nav(NavInput::Back)));
            let b = back();
            let p = Vec2 {
                x: b.x + 1.0,
                y: b.y + 1.0,
            };
            screen.handle(UiInput::PointerPressed(p));
            assert!(
                screen.handle(UiInput::PointerReleased(p)),
                "the button leaves"
            );
        });
        // Without a finger Esc leaves, as before; and a screen that does not wait lets Back go on as it did.
        assert!(screen.handle(UiInput::Nav(NavInput::Back)));
        let mut screen = StatisticsScreen::new(stats(None));
        screen.update(GRACE);
        crate::finger::with_press(Some(110.0), || {
            assert!(screen.handle(UiInput::Nav(NavInput::Back)));
        });
    }

    /// T09-913: a key held or mashed as the level ended does not skip the statistics unread.
    #[test]
    fn nothing_leaves_in_the_first_half_second() {
        let mut screen = StatisticsScreen::new(stats(None));
        let b = button();
        let on = Vec2 {
            x: b.x + 4.0,
            y: b.y + 4.0,
        };
        for input in [
            UiInput::Nav(NavInput::Activate),
            UiInput::Nav(NavInput::Back),
        ] {
            assert!(!screen.handle(input), "at once");
        }
        screen.update(GRACE * 0.9);
        assert!(
            !screen.handle(UiInput::Nav(NavInput::Activate)),
            "still too early"
        );
        // A click that began in the grace time is not one when it ends after it.
        screen.handle(UiInput::PointerPressed(on));
        screen.update(GRACE * 0.2);
        assert!(!screen.handle(UiInput::PointerReleased(on)));
        // After it, a fresh press leaves, with the key and with the pointer.
        assert!(screen.handle(UiInput::Nav(NavInput::Activate)));
        assert!(screen.handle(UiInput::Nav(NavInput::Back)));
        screen.handle(UiInput::PointerPressed(on));
        assert!(screen.handle(UiInput::PointerReleased(on)));
    }

    #[test]
    fn a_co_op_level_lists_what_each_player_did() {
        let player = |i: u32| StatisticsPlayer {
            name: format!("Player {i}"),
            score: i64::from(i) * 100,
            kills: i,
            deaths: 2,
            local: i == 1,
        };
        let alone = StatisticsScreen::new(stats(Some(2))).lines();
        let team = StatisticsScreen::new(stats(Some(2))).with_players((0..8).map(player).collect());
        let lines = team.lines();
        assert_eq!(lines.len(), alone.len() + 16);
        let own = lines.iter().find(|l| l.text == "Player 1").unwrap();
        assert_eq!(own.color, OWN);
        assert!(
            lines
                .iter()
                .any(|l| l.text == "score 700   kills 7   deaths 2" && l.y < PLAYERS_END)
        );
    }

    fn stats(lives: Option<u32>) -> Statistics {
        Statistics {
            score: 100,
            difficulty: "NORMAL",
            kills: 61,
            kills_total: 63,
            secrets: 4,
            secrets_total: 5,
            lives,
            playing_seconds: 3725,
            par_seconds: 900,
            bonuses: [5_000, 610, 800, 2_000, 0],
            medal: None,
            cheated: false,
        }
    }

    fn run(screen: &mut StatisticsScreen, seconds: f32) {
        for _ in 0..(seconds * STEPS_PER_SECOND).round() as u32 {
            screen.update(1.0 / STEPS_PER_SECOND);
        }
    }

    fn shown(screen: &StatisticsScreen) -> Vec<String> {
        let mut list = DrawList::default();
        screen.draw(&mut list);
        let all = list.texts.iter().chain(&list.titles);
        all.map(|t| t.text.to_string()).collect()
    }

    #[test]
    fn the_bonuses_count_one_after_the_other_into_the_totals() {
        let mut screen = StatisticsScreen::new(stats(Some(2)));
        run(&mut screen, 0.5);
        let c = screen.counted();
        assert!(c[0] > 0 && c[0] < 5_000 && c[1..] == [0; 4], "{c:?}");
        run(&mut screen, 10.0);
        assert_eq!(screen.counted(), [5_000, 610, 800, 2_000, 0]);
        let texts = shown(&screen);
        for want in ["8410", "8510", "4/5", "01:02:05", "00:15:00", "LIVES:"] {
            assert!(texts.iter().any(|t| t == want), "{want}: {texts:?}");
        }
    }

    #[test]
    fn the_counters_make_their_sounds() {
        let mut screen = StatisticsScreen::new(stats(Some(2)));
        assert!(!screen.counting());
        run(&mut screen, 0.1);
        assert!(screen.counting(), "the loop plays while the first rises");
        let mut made = screen.take_sounds();
        run(&mut screen, 10.0);
        made.extend(screen.take_sounds());
        assert!(!screen.counting());
        let count = |what| made.iter().filter(|&&s| s == what).count();
        assert_eq!(count(StatisticsSound::CountEnd), 4, "one per bonus counted");
        assert_eq!(count(StatisticsSound::Zero), 1, "the time bonus is nothing");
        assert!(screen.take_sounds().is_empty());
    }

    #[test]
    fn alone_the_page_has_the_layouts_places_and_a_team_keeps_its_own() {
        // `CMSStatistics` gives its labels by their middle: the 256-wide captions start at 72, the title at 54.5.
        let at = |lines: &[StatisticsLine], text: &str| {
            let l = lines.iter().find(|l| l.text == text).unwrap();
            (l.x, l.y)
        };
        let alone = StatisticsScreen::new(stats(Some(2))).lines();
        assert_eq!(at(&alone, "STATISTICS"), (54.5, 70.5));
        assert_eq!(at(&alone, "SCORE:"), (72.0, 144.0));
        assert_eq!(at(&alone, "BONUSES:"), (392.0, 148.0));
        let team = StatisticsScreen::new(stats(Some(2))).with_players(vec![StatisticsPlayer {
            name: "A".into(),
            score: 1,
            kills: 1,
            deaths: 0,
            local: true,
        }]);
        assert_eq!(at(&team.lines(), "SCORE:"), (200.0, 160.0));
    }

    #[test]
    fn the_logo_and_the_captions_in_the_title_font() {
        let screen = StatisticsScreen::new(stats(None));
        let mut list = DrawList::default();
        screen.draw(&mut list);
        assert!(list.pictures.iter().any(|p| p.image == MenuImage::Logo));
        assert!(list.titles.iter().any(|t| t.text == "SCORE:"));
        assert!(list.texts.iter().any(|t| t.text == "NORMAL"));
    }

    #[test]
    fn the_numbers_are_in_the_large_verdana_and_the_captions_in_zurich() {
        let screen = StatisticsScreen::new(stats(Some(2)));
        let lines = screen.lines();
        let font = |text: &str| lines.iter().find(|l| l.text == text).map(|l| l.font);
        assert_eq!(font("SCORE:"), Some(StatisticsFont::Zurich));
        assert_eq!(font("NORMAL"), Some(StatisticsFont::VerdanaLarge));
        assert_eq!(font("BONUSES:"), Some(StatisticsFont::ZurichSmall));
    }

    #[test]
    fn the_medal_and_its_caption_stand_only_with_a_medal() {
        let medal_of = |screen: &StatisticsScreen| {
            let mut list = DrawList::default();
            screen.draw(&mut list);
            let picture = list
                .pictures
                .iter()
                .any(|p| p.image == MenuImage::Medal(Medal::Gold));
            (picture, shown(screen).iter().any(|t| t == "MEDAL:"))
        };
        assert_eq!(
            medal_of(&StatisticsScreen::new(stats(None))),
            (false, false)
        );
        let gold = Statistics {
            medal: Some(Medal::Gold),
            ..stats(None)
        };
        assert_eq!(medal_of(&StatisticsScreen::new(gold)), (true, true));
    }

    #[test]
    fn a_cheat_takes_the_medals_place() {
        let cheated = Statistics {
            medal: Some(Medal::Gold),
            cheated: true,
            ..stats(None)
        };
        let screen = StatisticsScreen::new(cheated);
        assert_eq!(screen.medal(), None);
        let texts = shown(&screen);
        assert!(texts.iter().any(|t| t == "YOU CHEATED!"));
        assert!(!texts.iter().any(|t| t == "MEDAL:"));
        let honest = StatisticsScreen::new(stats(None));
        assert!(!shown(&honest).iter().any(|t| t == "YOU CHEATED!"));
    }

    #[test]
    fn without_lives_their_row_is_left_out() {
        let mut screen = StatisticsScreen::new(Statistics {
            bonuses: [1_000, 0, 0, 0, 0],
            ..stats(None)
        });
        run(&mut screen, 10.0);
        assert!(!shown(&screen).iter().any(|t| t == "LIVES:"));
    }

    #[test]
    fn accept_back_and_the_button_leave_and_nothing_else_does() {
        let mut screen = StatisticsScreen::new(stats(None));
        screen.update(GRACE);
        assert!(screen.handle(UiInput::Nav(NavInput::Activate)));
        assert!(screen.handle(UiInput::Nav(NavInput::Back)));
        assert!(!screen.handle(UiInput::Nav(NavInput::Down)));
        let b = button();
        let on = Vec2 {
            x: b.x + 4.0,
            y: b.y + 4.0,
        };
        let off = Vec2 { x: 1.0, y: 1.0 };
        assert!(!screen.handle(UiInput::PointerPressed(off)));
        assert!(!screen.handle(UiInput::PointerReleased(on)));
        assert!(!screen.handle(UiInput::PointerPressed(on)));
        assert!(screen.handle(UiInput::PointerReleased(on)));
        // The bar's "back" leaves too.
        let r = back();
        let back_on = Vec2 {
            x: r.x + 4.0,
            y: r.y + 4.0,
        };
        assert!(!screen.handle(UiInput::PointerPressed(back_on)));
        assert!(screen.handle(UiInput::PointerReleased(back_on)));
    }
}
