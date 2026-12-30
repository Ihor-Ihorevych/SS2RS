//! The **game-data import screens** (roadmap T03-007, `docs/ANDROID.md`): what a phone shows instead of the PC's
//! data-location wizard when there is no install yet.
//!
//! A state machine like the wizard: it takes [`UiInput`], gives back [`ImportCommand`]s for the app, and draws into a
//! [`DrawList`] in canvas units with the placeholder theme. It knows nothing of files or pickers: the app starts the picker and the
//! copy, and tells the screen where things stand with [`ImportScreen::show`].
//!
//! Everything is made for a finger: the buttons are 120 to 140 canvas units tall (about a centimetre on a phone) and the first
//! finger is already the mouse in the menus, so a tap is a click.
//!
//! ```text
//!   Welcome --Choose game folder--> Picking --picked--> Reading --found--> Copying --copied--> Verifying --ok--> Done
//!      ^                               |                    |                  |                   |
//!      +------------ Back ------------ Failed <------------ errors, Cancel -----+-------------------+
//! ```
//!
//! A running copy is not stopped by a stray Back or Cancel (a swipe at 80 % of 3 GB would throw the minutes away): the first one asks
//! "Stop the copy?" and only *Stop* cancels (T03-142). The picker and the first look at the folder lose nothing and cancel at once.

use ss2_core::input::NavInput;

use crate::data_wizard::{shorten_middle, wrap};
use crate::draw::{Color, DrawList, Quad, TextAlign, TextRun};
use crate::geometry::{CANVAS_W, Rect, Vec2};
use crate::import_texts as words;
use crate::l10n::StringTable;
use crate::menu::UiInput;
use crate::theme;

const GOOD: Color = Color([0.55, 0.90, 0.55, 1.0]);
const BAD: Color = Color([1.00, 0.45, 0.40, 1.0]);
const DIM: Color = Color([0.75, 0.77, 0.82, 1.0]);

/// The width of a line of body text, in characters, at the body size (the renderer breaks a line wider than about 1400 canvas units itself, which
/// would draw it over the next one).
pub const BODY_WRAP: usize = 80;
/// The most body lines drawn at the top of the page (the longest German or Russian welcome text with a copy that was cut off needs ten).
pub const MAX_BODY_LINES: usize = 11;
/// Where the first button of the welcome page is: the body stops above it.
const FIRST_BUTTON_Y: f32 = 600.0;

/// Where the line about the patch level of the copy is (T03-150): under the lowest button of the welcome page.
const COPY_LINE_Y: f32 = 1022.0;

const BODY_SIZE: f32 = 32.0;
const BODY_LINE: f32 = 42.0;
const BIG_W: f32 = 1100.0;
const BIG_H: f32 = 140.0;
const HALF_W: f32 = 540.0;
const HALF_H: f32 = 112.0;
const GAP: f32 = 20.0;

/// What the screen shows. The app sets it as the import moves on.
#[derive(Clone, Debug, PartialEq)]
pub enum ImportView {
    /// The explanation and the first choice.
    Welcome {
        /// The folder picked on an earlier run that the system still allows reading, by name.
        remembered: Option<String>,
        /// Whether a copy was begun and not finished (the app was closed, the card taken out).
        unfinished: bool,
    },
    /// The system's folder picker is open.
    Picking,
    /// A folder was chosen and is being looked at.
    Reading {
        /// Its name.
        folder: String,
    },
    /// Copying.
    Copying(CopyView),
    /// The copy is being checked as an install of the game.
    Verifying,
    /// It stopped.
    Failed {
        /// What happened.
        message: String,
        /// What to do about it.
        hint: String,
        /// Whether the same folder can be tried again (the copied files are kept).
        can_retry: bool,
    },
    /// The copy is complete and was accepted.
    Done,
}

/// The numbers of a copy as the screen shows them (formatted by the app).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CopyView {
    /// The folder copied from.
    pub folder: String,
    /// How much is done, 0 to 1.
    pub fraction: f32,
    /// `Copying file 2 of 5`.
    pub headline: String,
    /// `1.2 GB of 3.1 GB`.
    pub detail: String,
    /// `45 MB a second, about 2 minutes left`; empty while nobody can tell.
    pub pace: String,
    /// The file being copied.
    pub current: String,
    /// What is left behind, and why (one sentence), when something is.
    pub note: Option<String>,
    /// The sentences of the patch levels of the folder and the older copy, and of what the end of the copy takes away (T03-150), one per line;
    /// empty when there is nothing to say.
    pub patch: Vec<String>,
}

/// Whether the phone lets the app read the game folder in the main storage ("all files access", T03-080).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AccessState {
    /// Not a phone, or an Android that needs no permission: the screen has no such button.
    #[default]
    NotApplicable,
    /// Not allowed yet: the screen offers *Allow access to all files*.
    Needed,
    /// Allowed: the screen offers *Look for the folder again*.
    Granted,
}

/// The folder name the welcome screen asks the player to copy the install to.
pub const PHONE_FOLDER: &str = "SeriousSam2";

/// The *Cancel* button's text: the one of the co-op join (`SS2RSMsg.CancelJoin`), which says the same.
const CANCEL: &str = "Cancel";

/// What the app must do after an input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportCommand {
    /// Open the system's "all files access" settings for the app.
    AllowAccess,
    /// Look in the usual folders of the main storage again.
    Rescan,
    /// Show the system's folder picker.
    Pick,
    /// Import from the folder picked before.
    UseRemembered,
    /// Try the same folder again.
    Retry,
    /// Stop the copy (or the picker).
    Cancel,
    /// Go to the typed-path wizard of the PC.
    TypePath,
    /// Leave the application (or, from the menu, close the screen).
    Quit,
    /// Back to the welcome screen.
    Back,
    /// Leave the page that ends a copy in which a mod was left behind (T03-150) and start the game.
    Proceed,
}

/// The buttons, in the order the focus visits them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    Allow,
    Rescan,
    Pick,
    Remembered,
    Continue,
    TypePath,
    Quit,
    Cancel,
    Retry,
    Back,
    /// Leave the page that says which mods were not copied.
    Proceed,
    /// The answer "yes" to the question of a copy that runs.
    Stop,
    /// The answer "no".
    GoOn,
}

impl Row {
    /// The button for the folder picked before.
    fn picked_before(unfinished: bool) -> Self {
        if unfinished {
            Self::Continue
        } else {
            Self::Remembered
        }
    }

    fn label(self) -> &'static str {
        match self {
            Row::Allow => words::B_ALLOW,
            Row::Rescan => words::B_RESCAN,
            Row::Pick => words::B_PICK,
            Row::Remembered => words::B_AGAIN,
            Row::Continue => words::B_CONTINUE,
            Row::TypePath => words::B_TYPE_PATH,
            Row::Quit => words::B_QUIT,
            Row::Cancel => CANCEL,
            Row::Retry => words::B_RETRY,
            Row::Back => words::B_BACK,
            Row::Proceed => words::B_GO_ON,
            Row::Stop => words::B_STOP,
            Row::GoOn => words::B_GO_ON,
        }
    }

    /// What the app is told; `None` for a button the screen answers itself.
    fn command(self) -> Option<ImportCommand> {
        Some(match self {
            Row::Allow => ImportCommand::AllowAccess,
            Row::Rescan => ImportCommand::Rescan,
            Row::Pick => ImportCommand::Pick,
            Row::Remembered | Row::Continue => ImportCommand::UseRemembered,
            Row::TypePath => ImportCommand::TypePath,
            Row::Quit => ImportCommand::Quit,
            Row::Cancel | Row::Stop => ImportCommand::Cancel,
            Row::Retry => ImportCommand::Retry,
            Row::Back => ImportCommand::Back,
            Row::Proceed => ImportCommand::Proceed,
            Row::GoOn => return None,
        })
    }
}

/// The import screens. See the module documentation.
#[derive(Clone, Debug)]
pub struct ImportScreen {
    view: ImportView,
    message: Option<String>,
    can_type_path: bool,
    quit_label: &'static str,
    access: AccessState,
    focus: usize,
    pressed: Option<usize>,
    /// The question "Stop the copy?" is up (only while a copy runs).
    stop_asked: bool,
    /// The sentence about the patch level of the copy the app already has, on the welcome page (T03-150).
    copy_line: Option<String>,
    /// The sentence that names the mods that were not copied, which makes the page that ends the copy wait for a tap (T03-150).
    done_note: Option<String>,
    /// The language in force (T10-195): our own lines for every sentence of [`crate::import_texts`]; empty reads English.
    strings: StringTable,
}

impl ImportScreen {
    /// The welcome screen. `message` is a sentence for the top (why the screen shows), `can_type_path` offers the PC wizard.
    pub fn new(message: Option<String>, can_type_path: bool) -> Self {
        Self {
            view: ImportView::Welcome {
                remembered: None,
                unfinished: false,
            },
            message,
            can_type_path,
            quit_label: words::B_QUIT,
            access: AccessState::NotApplicable,
            focus: 0,
            pressed: None,
            stop_asked: false,
            copy_line: None,
            done_note: None,
            strings: StringTable::new(),
        }
    }

    /// Say on the welcome page which patch level the copy the app has already is at (T03-150): one English sentence of
    /// [`crate::import_texts`], `None` when there is no copy.
    pub fn set_copy_line(&mut self, line: Option<String>) {
        self.copy_line = line;
    }

    /// Make the page that ends a copy name the mods that were not copied (T03-150): one English sentence of [`crate::import_texts`]. With one the
    /// page waits for a tap on *Go on*; without, it is the short "Saved" that the app leaves at once.
    pub fn set_done_note(&mut self, note: Option<String>) {
        self.done_note = note;
    }

    /// The language the screen speaks in (T10-195): before there is game data only our own strings can be read.
    pub fn set_strings(&mut self, strings: StringTable) {
        self.strings = strings;
    }

    /// `text`, one of the sentences of the import (an English one with its holes filled), in the language in force; as it is when no line of ours fits it.
    #[must_use]
    pub fn say(&self, text: &str) -> String {
        crate::own_text::say(&self.strings, text).into_owned()
    }

    /// Name the quit button (the menu's entry says "Back to Menu").
    pub fn set_quit_label(&mut self, label: &'static str) {
        self.quit_label = label;
    }

    /// Say whether the app may read the main storage (adds the *Allow access* or *Look again* button to the welcome screen).
    pub fn set_access(&mut self, access: AccessState) {
        if self.access != access {
            self.access = access;
            self.focus = self.focus.min(self.rows().len().saturating_sub(1));
        }
    }

    /// Whether the app may read the main storage, as last set.
    pub fn access(&self) -> AccessState {
        self.access
    }

    /// Change the sentence at the top of the welcome screen.
    pub fn set_message(&mut self, message: Option<String>) {
        self.message = message;
    }

    /// What shows now.
    pub fn view(&self) -> &ImportView {
        &self.view
    }

    /// Show `view`. The focus goes to the first button when the screen changes kind, and stays when only numbers change.
    pub fn show(&mut self, view: ImportView) {
        let same_kind = std::mem::discriminant(&self.view) == std::mem::discriminant(&view);
        self.view = view;
        if !same_kind || !matches!(self.view, ImportView::Copying(_)) {
            self.stop_asked = false;
        }
        if !matches!(self.view, ImportView::Done) {
            self.done_note = None;
        }
        if !same_kind
            || matches!(
                self.view,
                ImportView::Welcome {
                    unfinished: true,
                    ..
                }
            )
        {
            // A copy that was cut off is what the player came back for.
            let next = self.rows().iter().position(|(r, _)| *r == Row::Continue);
            self.focus = next.unwrap_or(0);
            self.pressed = None;
        }
        self.focus = self.focus.min(self.rows().len().saturating_sub(1));
    }

    /// The buttons of the screen that shows, with their places.
    fn rows(&self) -> Vec<(Row, Rect)> {
        let center = |w: f32| (CANVAS_W - w) / 2.0;
        let big = |y: f32, h: f32| Rect {
            x: center(BIG_W),
            y,
            w: BIG_W,
            h,
        };
        let half = |y: f32, right: bool| Rect {
            x: if right {
                CANVAS_W / 2.0 + GAP / 2.0
            } else {
                CANVAS_W / 2.0 - GAP / 2.0 - HALF_W
            },
            y,
            w: HALF_W,
            h: HALF_H,
        };
        match &self.view {
            ImportView::Welcome {
                remembered,
                unfinished,
            } if self.access != AccessState::NotApplicable => {
                // The phone's first choice is the folder in the main storage; the picker's copy is the second way.
                let first = if self.access == AccessState::Needed {
                    Row::Allow
                } else {
                    Row::Rescan
                };
                let mut out = vec![(first, big(600.0, BIG_H))];
                let y = 600.0 + BIG_H + GAP;
                if remembered.is_some() {
                    out.push((Row::Pick, half(y, false)));
                    out.push((Row::picked_before(*unfinished), half(y, true)));
                } else {
                    out.push((Row::Pick, big(y, HALF_H)));
                }
                let y = y + HALF_H + GAP;
                if self.can_type_path {
                    out.push((Row::TypePath, half(y, false)));
                    out.push((Row::Quit, half(y, true)));
                } else {
                    out.push((Row::Quit, big(y, HALF_H)));
                }
                out
            }
            ImportView::Welcome {
                remembered,
                unfinished,
            } => {
                let mut out = vec![(Row::Pick, big(600.0, BIG_H))];
                let mut y = 600.0 + BIG_H + GAP;
                if remembered.is_some() {
                    out.push((Row::picked_before(*unfinished), big(y, HALF_H)));
                    y += HALF_H + GAP;
                }
                if self.can_type_path {
                    out.push((Row::TypePath, half(y, false)));
                    out.push((Row::Quit, half(y, true)));
                } else {
                    out.push((Row::Quit, big(y, HALF_H)));
                }
                out
            }
            ImportView::Copying(_) if self.stop_asked => {
                vec![
                    (Row::Stop, half(820.0, false)),
                    (Row::GoOn, half(820.0, true)),
                ]
            }
            ImportView::Picking | ImportView::Reading { .. } | ImportView::Copying(_) => {
                vec![(Row::Cancel, big(870.0, BIG_H))]
            }
            ImportView::Failed { can_retry, .. } => {
                let mut out = Vec::new();
                if *can_retry {
                    out.push((Row::Retry, half(820.0, false)));
                    out.push((Row::Back, half(820.0, true)));
                } else {
                    out.push((Row::Back, big(820.0, BIG_H)));
                }
                out
            }
            ImportView::Done if self.done_note.is_some() => {
                vec![(Row::Proceed, big(870.0, BIG_H))]
            }
            ImportView::Verifying | ImportView::Done => Vec::new(),
        }
    }

    /// The buttons and where they are, for a test or a hit test: (label, rectangle).
    pub fn buttons(&self) -> Vec<(&'static str, Rect)> {
        self.rows()
            .into_iter()
            .map(|(row, rect)| {
                let label = if row == Row::Quit {
                    self.quit_label
                } else {
                    row.label()
                };
                (label, rect)
            })
            .collect()
    }

    fn hit(&self, p: Vec2) -> Option<usize> {
        self.rows().iter().position(|(_, r)| r.contains(p))
    }

    fn activate(&mut self, index: usize) -> Option<ImportCommand> {
        let row = self.rows().get(index).map(|(row, _)| *row)?;
        match row {
            // A copy that runs is asked about first; the answer "go on" is the one the focus starts on.
            Row::Cancel if matches!(self.view, ImportView::Copying(_)) => {
                self.ask_to_stop();
                None
            }
            Row::GoOn => {
                self.stop_asked = false;
                self.focus = 0;
                None
            }
            Row::Stop => {
                self.stop_asked = false;
                self.focus = 0;
                row.command()
            }
            _ => row.command(),
        }
    }

    fn ask_to_stop(&mut self) {
        self.stop_asked = true;
        self.pressed = None;
        // Go on is the safe answer, so a second stray tap or Enter does no harm.
        self.focus = 1;
    }

    /// What Back (Escape, the phone's Back button) does here.
    fn back(&mut self) -> Option<ImportCommand> {
        match &self.view {
            // Like the wizard: the first Back only points at Quit, so a stray Back does not close the app.
            ImportView::Welcome { .. } => {
                let rows = self.rows();
                let quit = rows.iter().position(|(r, _)| *r == Row::Quit);
                if quit == Some(self.focus) {
                    Some(ImportCommand::Quit)
                } else {
                    self.focus = quit.unwrap_or(0);
                    None
                }
            }
            ImportView::Copying(_) if self.stop_asked => {
                // Back on the question is "no", like the button the focus stands on.
                self.stop_asked = false;
                self.focus = 0;
                None
            }
            ImportView::Copying(_) => {
                self.ask_to_stop();
                None
            }
            ImportView::Picking | ImportView::Reading { .. } => Some(ImportCommand::Cancel),
            ImportView::Failed { .. } => Some(ImportCommand::Back),
            ImportView::Verifying | ImportView::Done => None,
        }
    }

    /// Feed one input.
    pub fn handle(&mut self, input: UiInput) -> Option<ImportCommand> {
        let n = self.rows().len();
        match input {
            UiInput::Nav(NavInput::Up | NavInput::Left) if n > 0 => {
                self.focus = (self.focus + n - 1) % n;
                None
            }
            UiInput::Nav(NavInput::Down | NavInput::Right) if n > 0 => {
                self.focus = (self.focus + 1) % n;
                None
            }
            UiInput::Nav(NavInput::Activate) => self.activate(self.focus),
            UiInput::Nav(NavInput::Back) => self.back(),
            UiInput::Nav(_) => None,
            UiInput::PointerMoved(p) => {
                if let Some(i) = self.hit(p) {
                    self.focus = i;
                }
                None
            }
            UiInput::PointerPressed(p) => {
                self.pressed = self.hit(p);
                if let Some(i) = self.pressed {
                    self.focus = i;
                }
                None
            }
            UiInput::PointerReleased(p) => match (self.pressed.take(), self.hit(p)) {
                (Some(a), Some(b)) if a == b => self.activate(a),
                _ => None,
            },
        }
    }

    // -----------------------------------------------------------------------------------------------------------------------------
    // Drawing

    fn text(
        list: &mut DrawList,
        pos: Vec2,
        size: f32,
        color: Color,
        align: TextAlign,
        text: impl Into<std::borrow::Cow<'static, str>>,
    ) {
        list.texts.push(TextRun {
            pos,
            text: text.into(),
            size,
            color,
            align,
            wrap: None,
            spans: Vec::new(),
        });
    }

    fn centered(
        list: &mut DrawList,
        y: f32,
        size: f32,
        color: Color,
        text: impl Into<std::borrow::Cow<'static, str>>,
    ) {
        Self::text(
            list,
            Vec2 {
                x: CANVAS_W / 2.0,
                y,
            },
            size,
            color,
            TextAlign::Center,
            text,
        );
    }

    /// Wrapped body text, centred, starting at `y`; returns the y below it.
    fn paragraph(list: &mut DrawList, y: f32, color: Color, text: &str, max_lines: usize) -> f32 {
        let mut lines = wrap(text, BODY_WRAP);
        let cut = lines.len() > max_lines;
        lines.truncate(max_lines);
        if cut && let Some(last) = lines.last_mut() {
            last.push_str(" ...");
        }
        let mut y = y;
        for line in lines {
            Self::centered(list, y, BODY_SIZE, color, line.trim_end().to_owned());
            y += BODY_LINE;
        }
        y
    }

    fn buttons_into(&self, list: &mut DrawList) {
        for (i, (label, rect)) in self.buttons().into_iter().enumerate() {
            list.quads.push(Quad {
                rect,
                color: if i == self.focus {
                    theme::FOCUSED
                } else {
                    theme::IDLE
                },
            });
            Self::text(
                list,
                Vec2 {
                    x: rect.x + rect.w / 2.0,
                    y: rect.y + rect.h / 2.0 - 25.0,
                },
                46.0,
                theme::TEXT,
                TextAlign::Center,
                self.say(label),
            );
        }
    }

    /// Replace the contents of `list` with the screen.
    pub fn draw_into(&self, list: &mut DrawList) {
        list.clear();
        match &self.view {
            ImportView::Welcome {
                remembered,
                unfinished,
            } => {
                Self::centered(list, 40.0, 68.0, theme::TEXT, self.say(words::TITLE));
                let mut y = 130.0;
                if let Some(message) = &self.message {
                    y = Self::paragraph(list, y, DIM, &shorten_middle(&self.say(message), 190), 2)
                        + 10.0;
                }
                let mut body = if self.access == AccessState::NotApplicable {
                    self.say(words::BODY_PLAIN)
                } else {
                    let text = if self.access == AccessState::Needed {
                        words::BODY_NEEDED
                    } else {
                        words::BODY_GRANTED
                    };
                    self.say(&text.replace("{folder}", PHONE_FOLDER))
                };
                body.push_str(&format!(" {}", self.say(words::MODS_TOO)));
                if let Some(name) = remembered {
                    let name = shorten_middle(name, 40);
                    if *unfinished {
                        let sentence = words::UNFINISHED_COPY.replace("{name}", &name);
                        body.insert_str(0, &format!("{} ", self.say(&sentence)));
                    } else {
                        let sentence = words::LAST_PICK.replace("{name}", &name);
                        body.push_str(&format!(" {}", self.say(&sentence)));
                    }
                }
                // As many lines as fit above the buttons: a page with a message above the text has one line less than one without.
                let room = ((FIRST_BUTTON_Y - 8.0 - BODY_SIZE - y) / BODY_LINE + 0.001).floor();
                let lines = (room as usize + 1).min(MAX_BODY_LINES);
                Self::paragraph(list, y, theme::TEXT, &body, lines);
                // Below the buttons, so that the explanation keeps its room: the patch level of the copy the app has, before the player copies again.
                if let Some(line) = &self.copy_line {
                    Self::centered(list, COPY_LINE_Y, 30.0, DIM, self.say(line));
                }
            }
            ImportView::Picking => {
                Self::centered(list, 300.0, 64.0, theme::TEXT, self.say(words::PICK_TITLE));
                Self::paragraph(list, 420.0, DIM, &self.say(words::PICK_BODY), 6);
            }
            ImportView::Reading { folder } => {
                Self::centered(list, 300.0, 64.0, theme::TEXT, self.say(words::LOOKING));
                Self::centered(list, 400.0, 36.0, DIM, shorten_middle(folder, 70));
            }
            ImportView::Copying(copy) => self.draw_copying(list, copy),
            ImportView::Verifying => {
                Self::centered(list, 400.0, 64.0, theme::TEXT, self.say(words::CHECKING));
                Self::centered(list, 500.0, 32.0, DIM, self.say(words::CHECKING_NOTE));
            }
            ImportView::Failed { message, hint, .. } => {
                Self::centered(list, 120.0, 64.0, BAD, self.say(words::STOPPED));
                let y = Self::paragraph(list, 240.0, theme::TEXT, &self.say(message), 6);
                Self::paragraph(list, y + 30.0, DIM, &self.say(hint), 4);
            }
            ImportView::Done => match &self.done_note {
                Some(note) => {
                    Self::centered(list, 160.0, 60.0, GOOD, self.say(words::SAVED_MODS));
                    Self::paragraph(list, 290.0, theme::TEXT, &self.say(note), 8);
                }
                None => Self::centered(list, 420.0, 64.0, GOOD, self.say(words::SAVED)),
            },
        }
        self.buttons_into(list);
    }

    fn draw_copying(&self, list: &mut DrawList, copy: &CopyView) {
        Self::centered(
            list,
            90.0,
            68.0,
            theme::TEXT,
            self.say(words::COPYING_TITLE),
        );
        Self::centered(list, 190.0, 34.0, DIM, shorten_middle(&copy.folder, 70));
        if !self.stop_asked {
            for (i, line) in copy.patch.iter().take(3).enumerate() {
                Self::centered(list, 226.0 + 30.0 * i as f32, 26.0, DIM, self.say(line));
            }
        }
        if self.stop_asked {
            // The numbers give way to the question; the bar stays, so the player sees what a stop would leave.
            Self::bar(list, copy.fraction);
            Self::centered(list, 470.0, 64.0, theme::TEXT, self.say(words::STOP_ASK));
            Self::centered(list, 570.0, 40.0, DIM, self.say(words::STOP_NOTE));
            return;
        }
        Self::bar(list, copy.fraction);
        Self::centered(list, 440.0, 44.0, theme::TEXT, self.say(&copy.headline));
        Self::centered(list, 505.0, 38.0, DIM, self.say(&copy.detail));
        if !copy.pace.is_empty() {
            Self::centered(list, 557.0, 38.0, theme::TEXT, self.say(&copy.pace));
        }
        if !copy.current.is_empty() {
            Self::centered(list, 612.0, 30.0, DIM, shorten_middle(&copy.current, 70));
        }
        if let Some(note) = &copy.note {
            Self::paragraph(list, 664.0, DIM, &self.say(note), 3);
        }
        Self::centered(list, 806.0, 30.0, DIM, self.say(words::KEEP_OPEN));
    }

    /// The progress bar with its percentage.
    fn bar(list: &mut DrawList, fraction: f32) {
        // The bar.
        let track = Rect {
            x: 260.0,
            y: 330.0,
            w: CANVAS_W - 520.0,
            h: 64.0,
        };
        list.quads.push(Quad {
            rect: track,
            color: theme::TRACK,
        });
        let fraction = fraction.clamp(0.0, 1.0);
        if fraction > 0.0 {
            list.quads.push(Quad {
                rect: Rect {
                    w: track.w * fraction,
                    ..track
                },
                color: theme::FOCUSED,
            });
        }
        Self::centered(
            list,
            track.y + 8.0,
            44.0,
            theme::TEXT,
            format!("{}%", (fraction * 100.0).floor() as u32),
        );
    }

    /// The screen as a fresh draw list.
    pub fn draw(&self) -> DrawList {
        let mut list = DrawList::default();
        self.draw_into(&mut list);
        list
    }
}

#[cfg(test)]
#[path = "import_screen_tests.rs"]
mod tests;
