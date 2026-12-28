//! The single player set-up screen (T10-164, the original's `CMSSinglePlayerSettings`): seven option boxes, a start
//! button and a way to the level list, between the choice of a level and the game.
//!
//! The screen only holds the choices and the focus: the host draws [`SetupScreen::draw`] (the original's look comes
//! from [`crate::menu_skin::MenuSkin::draw_list`]) and acts on the [`SetupCommand`] of [`SetupScreen::handle`].
//!
//! ```
//! use ss2_core::input::NavInput;
//! use ss2_ui::UiInput;
//! use ss2_ui::single_setup::{SetupCommand, SetupOptions, SetupScreen};
//!
//! let mut screen = SetupScreen::new(SetupOptions::default(), "Jungle");
//! assert_eq!(screen.handle(UiInput::Nav(NavInput::Activate)), Some(SetupCommand::Start));
//! ```

use std::borrow::Cow;

use ss2_core::input::NavInput;

use crate::draw::{Color, DrawList, Quad, TextAlign, TextRun};
use crate::finger;
use crate::geometry::{CANVAS_W, Rect, Vec2};
use crate::menu::UiInput;
use crate::side_actions::{draw_finger_back, finger_back};
use crate::theme;

/// The values of the "enemy max multiplier" box, per cent.
pub const MAX_MULTIPLIERS: [i32; 18] = [
    50, 75, 100, 125, 150, 175, 200, 225, 250, 275, 300, 400, 500, 600, 700, 800, 900, 1000,
];
/// The largest enemy multiplier of the box (`11X`); the smallest is `2X`, below it `NONE`.
pub const LARGEST_MULTIPLIER: i32 = 11;
const DIFFICULTIES: [&str; 5] = ["TOURIST", "EASY", "NORMAL", "HARD", "SERIOUS"];

/// The option rows, in the order of the original's page.
const LABELS: [&str; 7] = [
    "DIFFICULTY",
    "ENEMY MULTIPLIER",
    "ENEMY MAX MULTIPLIER",
    "ENABLE ROCKET JUMPING",
    "USE COMBO WEAPONS",
    "ENABLE SPRINTING",
    "USE LIVES",
];
/// The focus row of "start game"; the rows before it are the option boxes.
const START: usize = LABELS.len();
/// The focus row of "select level".
const SELECT: usize = START + 1;

const ROW_W: f32 = 1100.0;
const ROW_H: f32 = 48.0;
const ROW_PITCH: f32 = 58.0;
const ROWS_TOP: f32 = 210.0;
/// With a finger the seven boxes scroll above two buttons side by side: the buttons' top and where the boxes end
/// (T03-106).
const TOUCH_BUTTONS_TOP: f32 = 750.0;
const TOUCH_ROWS_END: f32 = 735.0;
/// The line that says what the keys do, where the level list has it.
const HINT_Y: f32 = 944.0;

/// What the seven boxes hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetupOptions {
    /// 0 (Tourist) to 4 (Serious).
    pub difficulty: u8,
    /// How many times each spawner makes its enemies; below 2 is `NONE`.
    pub enemy_multiplier: i32,
    /// The limit of enemies alive, per cent.
    pub enemy_max_multiplier: i32,
    /// "Enable rocket jumping".
    pub rocket_jumping: bool,
    /// "Use combo weapons".
    pub combo_weapons: bool,
    /// "Enable sprinting".
    pub sprinting: bool,
    /// "Use lives".
    pub use_lives: bool,
}

impl Default for SetupOptions {
    fn default() -> Self {
        Self {
            difficulty: 2,
            enemy_multiplier: -1,
            enemy_max_multiplier: 100,
            rocket_jumping: false,
            combo_weapons: false,
            sprinting: false,
            use_lives: true,
        }
    }
}

/// What the host must do. Each of them keeps the boxes' values, as the original stores them on every way out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupCommand {
    /// Start the game on the chosen level.
    Start,
    /// Show the level list.
    SelectLevel,
    /// Close the screen.
    Back,
}

/// The state of the screen.
#[derive(Clone, Debug)]
pub struct SetupScreen {
    options: SetupOptions,
    level: String,
    focus: usize,
    pressed: Option<usize>,
    /// The press landed on [`finger_back`].
    pressed_back: bool,
    /// The player has a pad in his hands: the last line names its buttons ([`SetupScreen::set_pad`]).
    pad: bool,
    /// With a finger, the first box in view and what a drag left of a row.
    first: usize,
    pan_rest: f32,
}

impl SetupScreen {
    /// A screen showing `options` for the level named `level`, with the focus on "start game".
    pub fn new(options: SetupOptions, level: &str) -> Self {
        Self {
            options,
            level: level.to_string(),
            focus: START,
            pressed: None,
            pressed_back: false,
            pad: false,
            first: 0,
            pan_rest: 0.0,
        }
    }

    /// Whether the line at the bottom names the buttons of a pad instead of the keys.
    pub fn set_pad(&mut self, pad: bool) {
        self.pad = pad;
    }

    /// The values of the boxes now.
    pub fn options(&self) -> SetupOptions {
        self.options
    }

    /// The focused row, for the sound of moving it.
    pub fn focus(&self) -> usize {
        self.focus
    }

    /// React to one input.
    pub fn handle(&mut self, input: UiInput) -> Option<SetupCommand> {
        match input {
            UiInput::Nav(NavInput::Back) => return Some(SetupCommand::Back),
            UiInput::Nav(NavInput::Up) => {
                self.focus = (self.focus + SELECT) % (SELECT + 1);
                self.follow_focus();
            }
            UiInput::Nav(NavInput::Down) => {
                self.focus = (self.focus + 1) % (SELECT + 1);
                self.follow_focus();
            }
            UiInput::Nav(NavInput::Left) => self.turn(self.focus, -1),
            UiInput::Nav(NavInput::Right) => self.turn(self.focus, 1),
            UiInput::Nav(NavInput::Activate) => return self.activate(self.focus),
            UiInput::PointerMoved(p) => {
                if let Some(row) = self.row_at(p) {
                    self.focus = row;
                }
            }
            UiInput::PointerPressed(p) => {
                self.pressed_back = finger_back().is_some_and(|r| r.contains(p));
                self.pressed = self.row_at(p);
                if let Some(row) = self.pressed {
                    self.focus = row;
                }
            }
            UiInput::PointerReleased(p) => {
                let pressed = self.pressed.take();
                if std::mem::take(&mut self.pressed_back)
                    && finger_back().is_some_and(|r| r.contains(p))
                {
                    return Some(SetupCommand::Back);
                }
                if let Some(row) = pressed.filter(|&r| self.row_at(p) == Some(r)) {
                    return self.activate(row);
                }
            }
        }
        None
    }

    /// How many of the seven boxes are in view: all of them, or fewer for a finger, whose rows are taller.
    fn visible() -> usize {
        match finger::press() {
            Some(press) if press > ROW_PITCH => {
                (((TOUCH_ROWS_END - ROWS_TOP) / press).floor() as usize).clamp(2, START)
            }
            _ => START,
        }
    }

    /// Whether a finger can drag the boxes: not all of them are in view.
    pub fn scrollable(&self) -> bool {
        Self::visible() < START
    }

    /// Scroll by a finger dragging the boxes: they follow it, `canvas_dy` canvas units down when positive.
    pub fn pan(&mut self, canvas_dy: f32) {
        if !self.scrollable() || !canvas_dy.is_finite() {
            return;
        }
        self.pan_rest -= canvas_dy / finger::pitch(ROW_PITCH);
        let rows = self.pan_rest.trunc();
        self.pan_rest -= rows;
        let most = START - Self::visible();
        self.first = (self.first as isize + rows as isize).clamp(0, most as isize) as usize;
        if self.focus < START {
            self.focus = self
                .focus
                .clamp(self.first, self.first + Self::visible() - 1);
        }
    }

    /// Keep the focused box in view.
    fn follow_focus(&mut self) {
        let visible = Self::visible();
        if self.focus < START {
            if self.focus < self.first {
                self.first = self.focus;
            } else if self.focus >= self.first + visible {
                self.first = self.focus + 1 - visible;
            }
        }
        self.first = self.first.min(START - visible);
    }

    /// Where row `row` is now.
    fn rect(&self, row: usize) -> Rect {
        place(row, self.first)
    }

    fn row_at(&self, p: Vec2) -> Option<usize> {
        (0..=SELECT).find(|&row| self.rect(row).contains(p))
    }

    fn activate(&mut self, row: usize) -> Option<SetupCommand> {
        match row {
            START => Some(SetupCommand::Start),
            SELECT => Some(SetupCommand::SelectLevel),
            _ => {
                self.turn(row, 1);
                None
            }
        }
    }

    /// Turn the box of `row` by `step` places; the boxes go round.
    fn turn(&mut self, row: usize, step: i32) {
        let round = |at: i32, len: i32| (at + step).rem_euclid(len);
        let o = &mut self.options;
        match row {
            0 => o.difficulty = round(i32::from(o.difficulty.min(4)), 5) as u8,
            1 => {
                let at = multiplier_index(o.enemy_multiplier);
                let next = round(at, LARGEST_MULTIPLIER);
                o.enemy_multiplier = if next == 0 { -1 } else { next + 1 };
            }
            2 => {
                let at = max_index(o.enemy_max_multiplier);
                let next = round(at as i32, MAX_MULTIPLIERS.len() as i32);
                o.enemy_max_multiplier = MAX_MULTIPLIERS[next as usize];
            }
            3 => o.rocket_jumping = !o.rocket_jumping,
            4 => o.combo_weapons = !o.combo_weapons,
            5 => o.sprinting = !o.sprinting,
            6 => o.use_lives = !o.use_lives,
            _ => {}
        }
    }

    fn value(&self, row: usize) -> String {
        let o = &self.options;
        let yes = |on: bool| if on { "YES" } else { "NO" }.to_string();
        match row {
            0 => DIFFICULTIES[usize::from(o.difficulty.min(4))].to_string(),
            1 => match multiplier_index(o.enemy_multiplier) {
                0 => "NONE".to_string(),
                at => format!("{}X", at + 1),
            },
            2 => format!("{}%", MAX_MULTIPLIERS[max_index(o.enemy_max_multiplier)]),
            3 => yes(o.rocket_jumping),
            4 => yes(o.combo_weapons),
            5 => yes(o.sprinting),
            _ => yes(o.use_lives),
        }
    }

    /// Whether a multiplier is not at its default: the page then warns.
    fn warns(&self) -> bool {
        multiplier_index(self.options.enemy_multiplier) != 0
            || MAX_MULTIPLIERS[max_index(self.options.enemy_max_multiplier)] != 100
    }

    /// Append this frame's quads and texts to `out`.
    pub fn draw(&self, out: &mut DrawList) {
        let mut text = |x: f32, y: f32, s: Cow<'static, str>, size: f32, color, align| {
            out.texts.push(TextRun {
                pos: Vec2 { x, y },
                text: s,
                size,
                color,
                align,
                wrap: None,
                spans: Vec::new(),
            });
        };
        let middle = CANVAS_W / 2.0;
        let centre = TextAlign::Center;
        let title = "SINGLE PLAYER SETTINGS";
        text(middle, 80.0, title.into(), 56.0, theme::TEXT, centre);
        let level = Cow::Owned(self.level.clone());
        text(middle, 150.0, level, 32.0, theme::TEXT, centre);
        for row in 0..=SELECT {
            let r = self.rect(row);
            if r.h <= 0.0 {
                continue;
            }
            out.quads.push(Quad {
                rect: r,
                color: if row == self.focus {
                    theme::FOCUSED
                } else {
                    theme::IDLE
                },
            });
        }
        // The words keep their size and stand in the middle of a taller row.
        let y = |row: usize| {
            let r = self.rect(row);
            r.y + 8.0 + (r.h - ROW_H) / 2.0
        };
        for (row, label) in LABELS.iter().enumerate() {
            let r = self.rect(row);
            if r.h <= 0.0 {
                continue;
            }
            let (left, right) = (TextAlign::Left, TextAlign::Right);
            text(r.x + 24.0, y(row), (*label).into(), 32.0, theme::TEXT, left);
            let value = Cow::Owned(self.value(row));
            text(r.x + r.w - 24.0, y(row), value, 32.0, theme::TEXT, right);
        }
        for (row, label) in [(START, "START GAME"), (SELECT, "SELECT LEVEL")] {
            let r = self.rect(row);
            let x = if finger::on() {
                r.x + r.w / 2.0
            } else {
                middle
            };
            text(x, y(row), label.into(), 32.0, theme::TEXT, centre);
        }
        // Boxes above or below the ones in view.
        if finger::on() {
            let (first, last) = (
                self.rect(self.first),
                self.rect(self.first + Self::visible() - 1),
            );
            let size = finger::mark(32.0);
            let mut mark = |s: &'static str, r: Rect| {
                let (x, y) = (r.x + r.w + 24.0, r.y + (r.h - size) / 2.0);
                text(x, y, s.into(), size, theme::TEXT, TextAlign::Left);
            };
            if self.first > 0 {
                mark("^", first);
            }
            if self.first + Self::visible() < START {
                mark("v", last);
            }
        }
        if self.warns() {
            let below = if finger::on() {
                TOUCH_BUTTONS_TOP - 52.0
            } else {
                row_rect(SELECT).y + ROW_PITCH + 24.0
            };
            let warning = "Warning: These options may have detrimental effects on performance and \
                           gameplay. Use at your own risk.";
            let amber = Color([0.95, 0.75, 0.25, 1.0]);
            text(middle, below, warning.into(), 24.0, amber, centre);
        }
        let hint = if self.pad {
            "A: choose    Left/Right: change    B: back"
        } else if finger::on() {
            "Tap a box to change it, drag them to see the others."
        } else {
            "Enter: choose    Left/Right: change    Esc or right button: back"
        };
        let grey = Color([0.55, 0.55, 0.60, 1.0]);
        text(middle, HINT_Y, hint.into(), 28.0, grey, centre);
        draw_finger_back(out);
    }
}

/// The box's place for a multiplier: 0 is `NONE`, then 1 for `2X` and so on.
fn multiplier_index(multiplier: i32) -> i32 {
    if (2..=LARGEST_MULTIPLIER).contains(&multiplier) {
        multiplier - 1
    } else {
        0
    }
}

/// The box's place for a limit; a value the box does not have shows as 100%.
fn max_index(percent: i32) -> usize {
    MAX_MULTIPLIERS
        .iter()
        .position(|&v| v == percent)
        .unwrap_or(2)
}

/// Where row `row` is with `first` boxes scrolled off the top (only a finger scrolls).
fn place(row: usize, first: usize) -> Rect {
    let x = (CANVAS_W - ROW_W) / 2.0;
    let Some(press) = finger::press().filter(|p| *p > ROW_PITCH) else {
        // The two buttons stand a little apart from the boxes.
        let gap = if row >= START { 30.0 } else { 0.0 };
        return Rect {
            x,
            y: ROWS_TOP + row as f32 * ROW_PITCH + gap,
            w: ROW_W,
            h: ROW_H,
        };
    };
    if row >= START {
        // Side by side under the boxes: start on the left, the level list on the right.
        let w = (ROW_W - 20.0) / 2.0;
        return Rect {
            x: x + (row - START) as f32 * (w + 20.0),
            y: TOUCH_BUTTONS_TOP,
            w,
            h: press,
        };
    }
    let visible = SetupScreen::visible();
    match row.checked_sub(first).filter(|slot| *slot < visible) {
        Some(slot) => Rect {
            x,
            y: ROWS_TOP + slot as f32 * press,
            w: ROW_W,
            h: finger::row_height(ROW_PITCH, ROW_H),
        },
        // Out of view: nothing to press.
        None => Rect {
            x,
            y: ROWS_TOP,
            w: ROW_W,
            h: 0.0,
        },
    }
}

fn row_rect(row: usize) -> Rect {
    place(row, 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::CANVAS_H;

    fn nav(s: &mut SetupScreen, n: NavInput) -> Option<SetupCommand> {
        s.handle(UiInput::Nav(n))
    }

    fn screen() -> SetupScreen {
        SetupScreen::new(SetupOptions::default(), "Jungle")
    }

    #[test]
    fn it_opens_on_start_and_has_select_level_and_back() {
        let mut s = screen();
        assert_eq!(nav(&mut s, NavInput::Activate), Some(SetupCommand::Start));
        nav(&mut s, NavInput::Down);
        assert_eq!(
            nav(&mut s, NavInput::Activate),
            Some(SetupCommand::SelectLevel)
        );
        assert_eq!(nav(&mut s, NavInput::Back), Some(SetupCommand::Back));
        nav(&mut s, NavInput::Down);
        assert_eq!(s.focus(), 0, "goes round");
    }

    #[test]
    fn each_box_changes_its_own_option_and_goes_round() {
        let mut s = screen();
        nav(&mut s, NavInput::Down);
        nav(&mut s, NavInput::Down); // on the difficulty
        nav(&mut s, NavInput::Left);
        assert_eq!(s.options().difficulty, 1);
        nav(&mut s, NavInput::Down);
        nav(&mut s, NavInput::Left);
        assert_eq!(s.options().enemy_multiplier, 11, "NONE goes round to 11X");
        nav(&mut s, NavInput::Right);
        assert_eq!(s.options().enemy_multiplier, -1);
        nav(&mut s, NavInput::Right);
        assert_eq!(s.options().enemy_multiplier, 2);
        nav(&mut s, NavInput::Down);
        nav(&mut s, NavInput::Right);
        assert_eq!(s.options().enemy_max_multiplier, 125);
        for _ in 3..LABELS.len() {
            nav(&mut s, NavInput::Down);
            assert_eq!(nav(&mut s, NavInput::Activate), None);
        }
        let o = s.options();
        assert!(o.rocket_jumping && o.combo_weapons && o.sprinting && !o.use_lives);
    }

    #[test]
    fn a_click_turns_a_box_and_a_button_answers() {
        let mut s = screen();
        let centre = |row| {
            let r = row_rect(row);
            Vec2 {
                x: r.x + r.w / 2.0,
                y: r.y + r.h / 2.0,
            }
        };
        s.handle(UiInput::PointerPressed(centre(0)));
        assert_eq!(s.handle(UiInput::PointerReleased(centre(0))), None);
        assert_eq!(s.options().difficulty, 3);
        s.handle(UiInput::PointerPressed(centre(START)));
        assert_eq!(s.handle(UiInput::PointerReleased(centre(SELECT))), None);
        s.handle(UiInput::PointerPressed(centre(SELECT)));
        assert_eq!(
            s.handle(UiInput::PointerReleased(centre(SELECT))),
            Some(SetupCommand::SelectLevel)
        );
    }

    #[test]
    fn it_draws_the_values_and_warns_only_off_the_default() {
        let texts = |s: &SetupScreen| {
            let mut out = DrawList::default();
            s.draw(&mut out);
            assert!(out.texts.iter().all(|t| t.pos.y < CANVAS_H));
            out.texts
                .iter()
                .map(|t| t.text.to_string())
                .collect::<Vec<_>>()
        };
        let plain = texts(&screen());
        for wanted in ["Jungle", "NORMAL", "NONE", "100%", "START GAME"] {
            assert!(plain.iter().any(|t| t == wanted), "{wanted}: {plain:?}");
        }
        assert!(!plain.iter().any(|t| t.starts_with("Warning")));
        let harder = SetupScreen::new(
            SetupOptions {
                enemy_max_multiplier: 300,
                ..SetupOptions::default()
            },
            "Jungle",
        );
        assert!(texts(&harder).iter().any(|t| t.starts_with("Warning")));
    }
}
