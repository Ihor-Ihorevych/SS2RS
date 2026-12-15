//! The statistics screen at a level's end (T10-020b): the original's `CMSStatistics`, the
//! captions, rows and columns of its layout file on its 640 x 480 page. **Chosen:** how the text
//! sits in them (the captions' and numbers' alignment, the two totals of the bonus column moved
//! down so that nothing overlaps), the sizes and the font.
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

/// Canvas units in one of the page's.
const SCALE: f32 = CANVAS_H / 480.0;
/// The page's left edge on the canvas.
const LEFT: f32 = (CANVAS_W - 640.0 * SCALE) / 2.0;

const TEXT_SIZE: f32 = 40.0;
const BONUS_CAPTION_SIZE: f32 = 24.0;
const TITLE_SIZE: f32 = 56.0;
const CAPTION: Color = Color([1.0, 1.0, 1.0, 1.0]);
const VALUE: Color = Color([0.79, 0.80, 1.0, 1.0]);

/// The game's logo on the page: `SeriousSam2Logo`, its place and size.
const LOGO: [f32; 4] = [370.0, 15.0, 225.0, 75.0];

/// The button's place on the page.
const CONTINUE: [f32; 4] = [460.0, 408.0, 132.0, 32.0];

/// What the screen shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Statistics {
    /// The level's score.
    pub score: i64,
    /// The difficulty's name, as shown.
    pub difficulty: &'static str,
    /// Enemies killed.
    pub kills: u32,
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
}

/// The screen.
#[derive(Clone, Debug)]
pub struct StatisticsScreen {
    stats: Statistics,
    counted: [u32; 5],
    /// The counter at work and the steps it has had.
    at: (usize, u32),
    /// Time not yet made into a step.
    owed: f32,
    pressed: bool,
    /// Whether a counter is rising.
    rising: bool,
    /// The one-shot sounds not yet taken.
    sounds: Vec<StatisticsSound>,
}

fn button() -> Rect {
    let [x, y, w, h] = CONTINUE;
    Rect {
        x: LEFT + x * SCALE,
        y: y * SCALE,
        w: w * SCALE,
        h: h * SCALE,
    }
}

impl StatisticsScreen {
    /// The screen for `stats`, nothing counted yet.
    #[must_use]
    pub fn new(stats: Statistics) -> Self {
        Self {
            stats,
            counted: [0; 5],
            at: (0, 0),
            owed: 0.0,
            pressed: false,
            rising: false,
            sounds: Vec::new(),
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
        match input {
            UiInput::Nav(NavInput::Activate | NavInput::Back) => true,
            UiInput::PointerPressed(p) => {
                self.pressed = button().contains(p);
                false
            }
            UiInput::PointerReleased(p) => {
                std::mem::take(&mut self.pressed) && button().contains(p)
            }
            _ => false,
        }
    }

    /// Draw over the whole canvas.
    pub fn draw(&self, list: &mut DrawList) {
        let [x, y, w, h] = LOGO;
        list.pictures.push(Picture {
            image: MenuImage::Logo,
            rect: Rect {
                x: LEFT + x * SCALE,
                y: y * SCALE,
                w: w * SCALE,
                h: h * SCALE,
            },
            tint: Color([1.0; 4]),
        });
        // The captions are in the menus' title font, the numbers in the small one.
        let mut text = |x: f32, y: f32, size: f32, color, align, text: Cow<'static, str>| {
            let run = TextRun {
                pos: Vec2 {
                    x: LEFT + x * SCALE,
                    y: y * SCALE,
                },
                text,
                size,
                color,
                align,
            };
            if color == CAPTION {
                list.titles.push(run);
            } else {
                list.texts.push(run);
            }
        };
        let s = &self.stats;
        let bonus: u32 = self.counted.iter().fold(0, |sum, &n| sum.saturating_add(n));
        text(
            232.0,
            82.5,
            TITLE_SIZE,
            CAPTION,
            TextAlign::Left,
            "STATISTICS".into(),
        );

        // The captions on the left and the level's own numbers, each ending at 506.
        let mut row = |y: f32, caption: &'static str, value: String| {
            text(
                200.0,
                y,
                TEXT_SIZE,
                CAPTION,
                TextAlign::Left,
                caption.into(),
            );
            text(506.0, y, TEXT_SIZE, VALUE, TextAlign::Right, value.into());
        };
        row(160.0, "SCORE:", s.score.to_string());
        row(183.0, "DIFFICULTY:", s.difficulty.to_string());
        row(206.0, "KILLS:", s.kills.to_string());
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
        row(
            385.0,
            "TOTAL SCORE:",
            (s.score + i64::from(bonus)).to_string(),
        );

        // The bonuses in a column of their own, ending at 620.
        let shown = [183.0, 206.0, 229.0, 251.0, 300.0];
        for (i, (y, n)) in shown.into_iter().zip(self.counted).enumerate() {
            if i != 3 || s.lives.is_some() {
                text(
                    620.0,
                    y,
                    TEXT_SIZE,
                    VALUE,
                    TextAlign::Right,
                    n.to_string().into(),
                );
            }
        }
        text(
            620.0,
            350.0,
            TEXT_SIZE,
            VALUE,
            TextAlign::Right,
            bonus.to_string().into(),
        );
        for (y, caption) in [
            (164.0, "BONUSES:"),
            (278.0, "TIME BONUS:"),
            (330.0, "TOTAL BONUS:"),
        ] {
            text(
                620.0,
                y,
                BONUS_CAPTION_SIZE,
                CAPTION,
                TextAlign::Right,
                caption.into(),
            );
        }
        text(
            591.5,
            412.0,
            TEXT_SIZE,
            VALUE,
            TextAlign::Right,
            "CONTINUE".into(),
        );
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

    fn stats(lives: Option<u32>) -> Statistics {
        Statistics {
            score: 100,
            difficulty: "NORMAL",
            kills: 61,
            secrets: 4,
            secrets_total: 5,
            lives,
            playing_seconds: 3725,
            par_seconds: 900,
            bonuses: [5_000, 610, 800, 2_000, 0],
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
    fn the_logo_and_the_captions_in_the_title_font() {
        let screen = StatisticsScreen::new(stats(None));
        let mut list = DrawList::default();
        screen.draw(&mut list);
        assert!(list.pictures.iter().any(|p| p.image == MenuImage::Logo));
        assert!(list.titles.iter().any(|t| t.text == "SCORE:"));
        assert!(list.texts.iter().any(|t| t.text == "NORMAL"));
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
    }
}
