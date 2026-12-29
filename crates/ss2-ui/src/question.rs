//! The yes/no question the original's menus ask before they end something (T10-090): "Are you serious?"
//! over the main menu's Quit and "Do you want to leave the game?" over the pause menu's Quit, and (T10-092) "A
//! change has been detected..." over an options page left with edits still waiting for Apply.
//!
//! As in the original, the question opens with the focus on "No", the Back key is swallowed (only a
//! button answers) and the screen below stays as it was until the answer.

use ss2_core::input::NavInput;

use crate::finger;
use crate::geometry::{CANVAS_H, CANVAS_W, Rect, Vec2};
use crate::menu::UiInput;

/// Canvas units per unit of the original's 640 by 480 screen, across and down.
const SX: f32 = CANVAS_W / 640.0;
const SY: f32 = CANVAS_H / 480.0;

/// What is being asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Question {
    /// The main menu's Quit: end the program.
    QuitProgram,
    /// The pause menu's Quit: leave the level for the main menu.
    LeaveGame,
    /// T08-073: the pause menu's Quit while connected to a co-op host: leave for the main menu.
    LeaveCoopClient,
    /// T08-073: the pause menu's Quit while hosting a co-op game: it ends the game for everybody.
    LeaveCoopHost,
    /// T09-241: the pause menu's Restart Chapter (`ETRSInGameMenu`): the chapter starts again.
    RestartChapter,
    /// T09-912: the game-over screen's Restart Level: the level starts again from its beginning.
    RestartLevel,
    /// T09-912: a new game over an automatic save of the campaign, which it replaces.
    NewGame,
    /// An options page left (or another opened from it) with edits waiting for Apply: asked by the options panel,
    /// never by the menu.
    ApplyChanges,
    /// The Apply button of an options page: asked by the options panel, never by the menu (T10-092 follow-up).
    ApplySettings,
    /// The Defaults button of an options page: asked by the options panel, never by the menu.
    RestoreDefaults,
    /// Delete a player profile (T10-094): asked by the profile screen, never by the menu.
    DeleteProfile,
    /// "Continue Playing" without lives: the score is frozen until the end of the level (`ETRSInGameMessage`).
    ContinuePlaying,
    /// There is a newer version of the game (T12-029): asked by the host over the main menu ([`crate::Menu::ask`]).
    UpdateGame,
    /// T03-143: the same on a phone, where the game only opens the download and the player installs the file over the game.
    UpdateGameOnPhone,
    /// The new version is in place (T12-029): asked by the host over the main menu.
    RestartProgram,
}

impl Question {
    /// The lines of the question, as the original words them (`ETRSMainMenu`, `ETRSInGameMenu`).
    pub fn lines(self) -> &'static [&'static str] {
        match self {
            Question::QuitProgram => &["Are you serious?"],
            Question::LeaveGame => &[
                "Do you want to leave the game?",
                "All progress in this chapter will be lost.",
            ],
            Question::RestartChapter => &[
                "Are you sure you want to restart this chapter?",
                "All progress in this chapter will be lost.",
            ],
            // Stand-in: the original asks before it restarts a level (`btnRestartLevel_OnYes`), but its words are not known.
            Question::RestartLevel => &[
                "Are you sure you want to restart this level?",
                "All progress in this level will be lost.",
            ],
            Question::NewGame => &["Start a new game?", "Your automatic save will be replaced."],
            Question::LeaveCoopClient => &["Leave the game?"],
            Question::LeaveCoopHost => &["Leave? This ends the game for everybody."],
            // `ETRSVideoOptionsMenu.Changed`, in the box's width on two lines.
            Question::ApplyChanges => &[
                "A change has been detected.",
                "Do you want to apply these settings now?",
            ],
            // `ETRSVideoOptionsMenu.Apply` of the video page, split where the original's advanced page breaks it.
            Question::ApplySettings => &["Apply these settings", "(this might take a while)?"],
            // `ETRSVideoOptionsMenu.ResetToDefaults`.
            Question::RestoreDefaults => &["Restore default settings?"],
            Question::ContinuePlaying => &[
                "Are you sure you want to continue playing?",
                "Your score will be frozen until the end of this level.",
            ],
            Question::UpdateGame => &["A new version of SS2RS is out.", "Download it now?"],
            Question::UpdateGameOnPhone => &[
                "A new version of SS2RS is out.",
                "To install it, open the downloaded file; your saves and settings are kept.",
                "Download it now?",
            ],
            Question::RestartProgram => &["The new version is ready.", "Restart the game now?"],
            Question::DeleteProfile => &[
                "Are you sure you want to delete this player?",
                "Game progress and settings will be lost.",
            ],
        }
    }
}

/// The question as the skin draws it; the pointer uses the same rectangles.
#[derive(Clone, Debug, PartialEq)]
pub struct QuestionView {
    /// The lines of the question.
    pub lines: &'static [&'static str],
    /// The box around everything.
    pub panel: Rect,
    /// The "yes" button.
    pub yes: Rect,
    /// The "no" button.
    pub no: Rect,
    /// Whether "yes" has the focus (else "no").
    pub yes_focused: bool,
}

/// A rectangle of the original's screen, stretched to the canvas.
fn stretched(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect {
        x: x * SX,
        y: y * SY,
        w: w * SX,
        h: h * SY,
    }
}

/// The box and the two buttons, where the original's `CPopupMenuYesNo` has them: the box of the in-game menu (338 by 256 around the middle of the screen)
/// and YES and NO, 100 by 32, their middles at 265 and 374 across and 333 down.
fn places() -> (Rect, Rect, Rect) {
    (
        stretched(151.0, 112.0, 338.0, 256.0),
        finger::taller(stretched(215.0, 317.0, 100.0, 32.0)),
        finger::taller(stretched(324.0, 317.0, 100.0, 32.0)),
    )
}

/// What the question's input led to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    /// Still open.
    Open,
    /// Answered, yes.
    Yes,
    /// Answered, no.
    No,
}

/// An open question and its focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Asked {
    pub(crate) question: Question,
    yes: bool,
    /// The button the pointer went down on: `Some(true)` is "yes".
    pressed: Option<bool>,
}

impl Asked {
    /// A new question, "no" focused.
    pub(crate) fn new(question: Question) -> Asked {
        Asked {
            question,
            yes: false,
            pressed: None,
        }
    }

    /// Whether "yes" has the focus.
    pub(crate) fn yes_focused(&self) -> bool {
        self.yes
    }

    pub(crate) fn view(&self) -> QuestionView {
        let (panel, yes, no) = places();
        QuestionView {
            lines: self.question.lines(),
            panel,
            yes,
            no,
            yes_focused: self.yes,
        }
    }

    /// The button at `p`: `Some(true)` is "yes".
    fn target(p: Vec2) -> Option<bool> {
        let (_, yes, no) = places();
        if yes.contains(p) {
            Some(true)
        } else if no.contains(p) {
            Some(false)
        } else {
            None
        }
    }

    /// Whether letting the pointer go at `p` answers the question.
    pub(crate) fn release_activates(&self, p: Vec2) -> bool {
        self.pressed.is_some() && self.pressed == Self::target(p)
    }

    /// Take one input.
    pub(crate) fn handle(&mut self, input: UiInput) -> Answer {
        let target = Self::target;
        match input {
            // The original's popups swallow "back": only a button answers.
            UiInput::Nav(NavInput::Back) => {}
            UiInput::Nav(NavInput::Activate) => return answer(self.yes),
            UiInput::Nav(_) => self.yes = !self.yes,
            UiInput::PointerMoved(p) => {
                if let Some(hit) = target(p) {
                    self.yes = hit;
                }
            }
            UiInput::PointerPressed(p) => {
                self.pressed = target(p);
                if let Some(hit) = self.pressed {
                    self.yes = hit;
                }
            }
            UiInput::PointerReleased(p) => {
                let pressed = self.pressed.take();
                if pressed.is_some() && pressed == target(p) {
                    return answer(pressed == Some(true));
                }
            }
        }
        Answer::Open
    }
}

fn answer(yes: bool) -> Answer {
    if yes { Answer::Yes } else { Answer::No }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn centre(r: Rect) -> Vec2 {
        Vec2 {
            x: r.x + r.w / 2.0,
            y: r.y + r.h / 2.0,
        }
    }

    #[test]
    fn the_question_opens_on_no_and_back_is_swallowed() {
        let mut asked = Asked::new(Question::QuitProgram);
        assert!(!asked.yes_focused());
        assert_eq!(asked.handle(UiInput::Nav(NavInput::Back)), Answer::Open);
        assert_eq!(asked.handle(UiInput::Nav(NavInput::Activate)), Answer::No);
    }

    #[test]
    fn a_direction_moves_between_the_buttons_and_enter_answers() {
        let mut asked = Asked::new(Question::LeaveGame);
        assert_eq!(asked.handle(UiInput::Nav(NavInput::Left)), Answer::Open);
        assert!(asked.yes_focused());
        assert_eq!(asked.handle(UiInput::Nav(NavInput::Activate)), Answer::Yes);
        asked.handle(UiInput::Nav(NavInput::Down));
        assert!(!asked.yes_focused());
    }

    #[test]
    fn the_pointer_answers_on_release_over_the_button_it_went_down_on() {
        let view = Asked::new(Question::QuitProgram).view();
        let mut asked = Asked::new(Question::QuitProgram);
        let (yes, no) = (centre(view.yes), centre(view.no));
        asked.handle(UiInput::PointerMoved(yes));
        assert!(asked.yes_focused());
        asked.handle(UiInput::PointerPressed(yes));
        assert_eq!(asked.handle(UiInput::PointerReleased(no)), Answer::Open);
        asked.handle(UiInput::PointerPressed(yes));
        assert_eq!(asked.handle(UiInput::PointerReleased(yes)), Answer::Yes);
        asked.handle(UiInput::PointerPressed(no));
        assert_eq!(asked.handle(UiInput::PointerReleased(no)), Answer::No);
        // Outside both buttons nothing happens.
        let away = Vec2 { x: 5.0, y: 5.0 };
        asked.handle(UiInput::PointerPressed(away));
        assert_eq!(asked.handle(UiInput::PointerReleased(away)), Answer::Open);
    }
}
