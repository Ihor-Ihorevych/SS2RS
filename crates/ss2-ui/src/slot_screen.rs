//! The save and load screens (T10-033): a list of saved games with the picture and details of the one
//! under the focus, as the original's pause menu opens them (`CMSSaveGame`, `CMSLoadGame`).
//!
//! The save screen has a "new save" row first and asks "Overwrite?" before it writes over a save; both ways end
//! in the "Enter name" popup ([`crate::name_entry`]) for the name the save is listed by; the load screen loads
//! the row that is chosen. The screen only holds the list and the focus: the host reads the
//! files, draws [`SlotScreen::view`] with [`crate::menu_skin::MenuSkin::draw_slots`] and acts on the
//! [`SlotCommand`] that [`SlotScreen::handle`] returns.
//!
//! ```
//! use ss2_core::input::NavInput;
//! use ss2_ui::UiInput;
//! use ss2_ui::slot_screen::{SlotCommand, SlotEntry, SlotMode, SlotScreen};
//!
//! let entry = SlotEntry::new("quicksave.ss2save", "QUICK SAVE", "1_1_jungle", "Jungle");
//! let mut screen = SlotScreen::new(SlotMode::Load, vec![entry]);
//! assert_eq!(
//!     screen.handle(UiInput::Nav(NavInput::Activate)),
//!     Some(SlotCommand::Load("quicksave.ss2save".to_string()))
//! );
//! ```

use std::borrow::Cow;

use ss2_core::input::NavInput;

use crate::data_wizard::WizardInput;
use crate::draw::{DrawList, Quad, TextAlign, TextRun};
use crate::finger;
use crate::geometry::{CANVAS_H, CANVAS_W, Rect, Vec2};
use crate::menu::UiInput;
use crate::name_entry::{NameAnswer, NameEntry, NameView};
use crate::theme;

/// Canvas units per unit of the original's 640 by 480 screen, across and down.
const SX: f32 = CANVAS_W / 640.0;
const SY: f32 = CANVAS_H / 480.0;

/// Rows in view.
pub const VISIBLE_ROWS: usize = 9;
/// Rows the list moves per wheel notch.
const ROWS_PER_NOTCH: f32 = 2.0;

/// A rectangle of the original's screen, stretched to the canvas.
fn stretched(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect {
        x: x * SX,
        y: y * SY,
        w: w * SX,
        h: h * SY,
    }
}

/// Where visible row `slot` is.
fn row_rect(slot: usize) -> Rect {
    let first = stretched(54.5, 112.0, 310.0, 23.0);
    // With a finger the rows are as tall as it needs (T03-106).
    Rect {
        y: first.y + slot as f32 * finger::pitch(24.0 * SY),
        h: finger::row_height(24.0 * SY, 23.0 * SY),
        ..first
    }
}

/// How many rows are in view: fewer for a finger, whose rows are taller.
fn visible() -> usize {
    finger::rows(VISIBLE_ROWS, 24.0 * SY, 3)
}

/// The "yes" and "no" of the overwrite question.
fn confirm_rects() -> (Rect, Rect) {
    (
        crate::finger::taller(stretched(190.0, 250.0, 110.0, 26.0)),
        crate::finger::taller(stretched(340.0, 250.0, 110.0, 26.0)),
    )
}

/// The picture of the focused save: the original's loading picture is 4 by 3.
pub fn picture_rect() -> Rect {
    stretched(385.0, 112.0, 200.0, 150.0)
}

/// Which of the two screens it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotMode {
    /// Choose where to write the game being played.
    Save,
    /// Choose the game to load.
    Load,
    /// The Extras page (T10-091): the entries are the game's movies; choosing one gives [`SlotCommand::Load`] with it.
    Movies,
    /// The demos (T10-165): choosing one gives [`SlotCommand::Load`] with its file, and the host plays it.
    Demos,
    /// The mod page (T13-007): the entries are the install's mods, the row's right text says on or off, the details
    /// describe the mod; choosing one gives [`SlotCommand::Load`] with its id and the host turns it on or off. Left
    /// and right give [`SlotCommand::Move`]: the host changes the load order (T13-007b).
    Mods,
    /// The players of a co-op game (T10-018b): the entries are the others in it, the row's right text the ping;
    /// choosing one asks, and yes gives [`SlotCommand::Load`] with him: the host throws him out.
    Players,
    /// The levels a server's players may vote for (T10-151): choosing one asks, and yes gives [`SlotCommand::Load`] with it.
    Levels,
}

impl SlotMode {
    /// What the page says when its list is empty.
    pub(crate) fn nothing(self) -> &'static str {
        match self {
            Self::Movies => "No movies.",
            Self::Demos => "No demos.",
            Self::Mods => "No mods are installed.",
            Self::Players => "Nobody else is in the game.",
            Self::Levels => "No levels.",
            _ => "No saved games.",
        }
    }

    /// What to do about an empty list, when there is something to do (T03-061): the mod page says how a mod gets into the game, which is
    /// not the same on a phone (the import copies the mods of the game folder: choose it again) as on a PC (the files go into `Content`).
    pub(crate) fn nothing_to_do(self) -> Option<&'static str> {
        match self {
            Self::Mods if crate::finger::on() => Some(NO_MODS_PHONE),
            Self::Mods => Some(NO_MODS_PC),
            _ => None,
        }
    }
}

/// The hint of an empty mod page on a phone. Each has a line in `own_text::MESSAGES` and one in each language.
pub(crate) const NO_MODS_PHONE: &str = "To use a mod on this phone, add it to your Serious Sam 2 folder (on the phone, or on your PC before you copy the folder over): the mod's .mod and .nfo files and its own folder go into the folder Content. Then choose the game folder again (Choose Game Folder... in the main menu). The mod is copied with the game. A mod that needs program code of its own cannot run here.";
/// The hint of an empty mod page on a PC.
pub(crate) const NO_MODS_PC: &str = "To use a mod, put its files into the folder Content of the game: the .mod and .nfo files, and the mod's own folder with its .gro archives. Then open this page again. A mod that needs program code of its own cannot run here.";

/// One saved game in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotEntry {
    /// What the commands carry: the save's file name.
    pub file: String,
    /// The slot's name, "QUICK SAVE" or "SAVE 0003".
    pub name: String,
    /// The id of the level it was made in (for its picture).
    pub level_id: String,
    /// The level's name for the player.
    pub level: String,
    /// When it was written, in full.
    pub date: String,
    /// How long ago, short, shown in the row.
    pub age: String,
    /// How far the game was, a line each under the date (T10-053).
    pub details: Vec<String>,
}

impl SlotEntry {
    /// An entry without a date.
    pub fn new(file: &str, name: &str, level_id: &str, level: &str) -> Self {
        Self {
            file: file.to_string(),
            name: name.to_string(),
            level_id: level_id.to_string(),
            level: level.to_string(),
            date: String::new(),
            age: String::new(),
            details: Vec::new(),
        }
    }
}

/// What the host must do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SlotCommand {
    /// Load this save.
    Load(String),
    /// Write the game into a slot that is new, listed under this name.
    SaveNew(String),
    /// Write the game over this save (the player said yes), listed from now under this name.
    Overwrite(String, String),
    /// Close the screen.
    Back,
    /// The mod page: move the mod earlier (`false`) or later (`true`) in the load order.
    Move(String, bool),
}

/// Where the pointer was pressed, until it is released.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pressed {
    Back,
    Row(usize),
    Yes,
    No,
}

/// The question "Overwrite?" over one entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Confirm {
    entry: usize,
    yes: bool,
}

/// The "Enter name" popup and what it is for.
#[derive(Clone, Debug)]
struct Naming {
    entry: NameEntry,
    /// The save that is written over (an index into the entries), `None` for a new slot.
    over: Option<usize>,
}

/// The state of the save or load screen.
#[derive(Clone, Debug)]
pub struct SlotScreen {
    /// The list this one was opened from: "back" returns to it (T10-157).
    parent: Option<Box<SlotScreen>>,
    mode: SlotMode,
    entries: Vec<SlotEntry>,
    /// The focused row (in save mode row 0 is the new slot).
    focus: usize,
    scroll: usize,
    confirm: Option<Confirm>,
    naming: Option<Naming>,
    /// The name a new save is offered under.
    default_name: String,
    pressed: Option<Pressed>,
    wheel_rest: f32,
    message: Option<String>,
    /// What stands where a message would, while there is none.
    note: Option<String>,
}

/// One row to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct RowView {
    /// Where it is, in canvas units.
    pub rect: Rect,
    /// The slot's name.
    pub label: String,
    /// The small text at the right (how long ago).
    pub right: String,
    /// Whether it has the focus.
    pub focused: bool,
}

/// The overwrite question to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct ConfirmView {
    /// The "yes" button.
    pub yes: Rect,
    /// The "no" button.
    pub no: Rect,
    /// Whether "yes" has the focus (else "no").
    pub yes_focused: bool,
    /// The save that would be written over.
    pub name: String,
}

/// Everything a skin needs to draw the screen.
#[derive(Clone, Debug)]
pub struct SlotView<'a> {
    /// Which screen.
    pub mode: SlotMode,
    /// The rows in view.
    pub rows: Vec<RowView>,
    /// Rows above and below the ones in view.
    pub more_above: bool,
    /// See `more_above`.
    pub more_below: bool,
    /// The save under the focus, for the picture and the details; `None` on the new slot.
    pub detail: Option<&'a SlotEntry>,
    /// The overwrite question, if it is asked.
    pub confirm: Option<ConfirmView>,
    /// The "Enter name" popup, if it is up.
    pub naming: Option<NameView>,
    /// Why the last choice did not work, until the next input; else the screen's note ([`SlotScreen::set_note`]).
    pub message: Option<&'a str>,
}

impl SlotScreen {
    /// A screen over `entries` (newest first, as they are to be listed). The save screen starts on the new
    /// slot, the load screen on the first save.
    pub fn new(mode: SlotMode, entries: Vec<SlotEntry>) -> Self {
        Self {
            parent: None,
            mode,
            entries,
            focus: 0,
            scroll: 0,
            confirm: None,
            naming: None,
            default_name: String::new(),
            pressed: None,
            wheel_rest: 0.0,
            message: None,
            note: None,
        }
    }

    /// The name a new save is offered under (the original offers the level's name).
    pub fn set_default_name(&mut self, name: &str) {
        self.default_name = name.to_string();
    }

    /// Whether the "Enter name" popup is up (the keyboard then types).
    pub fn naming(&self) -> bool {
        self.naming.is_some()
    }

    /// Say why the last choice did not work (shown until the next key or click).
    pub fn set_message(&mut self, text: &str) {
        self.message = Some(text.to_string());
    }

    /// That line, while it stands.
    #[must_use]
    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    /// A line that stands under the list whenever there is no message (T08-099: where others join the game).
    pub fn set_note(&mut self, text: Option<String>) {
        self.note = text;
    }

    /// The focused row, for the sound of moving it.
    pub fn focus(&self) -> usize {
        self.focus
    }

    /// Put the focus on the row of `file`, when it is in the list (the mod page's rows move with the load order).
    pub fn focus_file(&mut self, file: &str) {
        if let Some(i) = self.entries.iter().position(|e| e.file == file) {
            self.set_focus(i + self.offset());
        }
    }

    /// New entries after the host changed something (the mod page turns a mod on or off); the focus stays on its row.
    /// An open question goes with the entry it is about.
    pub fn set_entries(&mut self, entries: Vec<SlotEntry>) {
        self.confirm = self.confirm.and_then(|asked| {
            let file = &self.entries[asked.entry].file;
            let entry = entries.iter().position(|e| e.file == *file)?;
            Some(Confirm { entry, ..asked })
        });
        self.entries = entries;
        self.set_focus(self.focus);
    }

    /// The same list anew, as the game goes on under it: the focus stays on its entry and the list where it was scrolled.
    pub fn refresh_entries(&mut self, entries: Vec<SlotEntry>) {
        let kept = self.focused().map(|e| e.file.clone());
        let scroll = self.scroll;
        self.set_entries(entries);
        if let Some(kept) = kept {
            self.focus_file(&kept);
        }
        self.scroll = scroll.min(self.max_scroll());
    }

    /// Which screen it is.
    pub fn mode(&self) -> SlotMode {
        self.mode
    }

    fn offset(&self) -> usize {
        usize::from(self.mode == SlotMode::Save)
    }

    fn rows(&self) -> usize {
        self.entries.len() + self.offset()
    }

    /// The entry of the focused row.
    pub fn focused(&self) -> Option<&SlotEntry> {
        self.entries.get(self.focus.checked_sub(self.offset())?)
    }

    /// Whether the overwrite question is up.
    pub fn asking(&self) -> bool {
        self.confirm.is_some()
    }

    fn max_scroll(&self) -> usize {
        self.rows().saturating_sub(visible())
    }

    fn set_focus(&mut self, row: usize) {
        self.focus = row.min(self.rows().saturating_sub(1));
        if self.focus < self.scroll {
            self.scroll = self.focus;
        } else if self.focus >= self.scroll + visible() {
            self.scroll = self.focus + 1 - visible();
        }
    }

    fn step(&mut self, dir: isize) {
        let n = self.rows() as isize;
        if n > 0 {
            self.set_focus((self.focus as isize + dir).rem_euclid(n) as usize);
        }
    }

    /// Scroll by a mouse wheel or trackpad: `lines` notches, positive up the list.
    pub fn wheel(&mut self, lines: f32) {
        if !lines.is_finite() || self.confirm.is_some() || self.naming.is_some() {
            return;
        }
        self.wheel_rest -= lines * ROWS_PER_NOTCH;
        let rows = self.wheel_rest.trunc();
        self.wheel_rest -= rows;
        self.scroll =
            (self.scroll as isize + rows as isize).clamp(0, self.max_scroll() as isize) as usize;
    }

    /// Whether a finger's drag scrolls the list (T03-146): not while the overwrite question or the name popup is over it (the
    /// buttons of a popup are pressed with a thumb that may roll).
    pub fn scrollable(&self) -> bool {
        self.confirm.is_none() && self.naming.is_none()
    }

    /// Scroll by a finger dragging the list (T03-051): the rows follow it, `canvas_dy` canvas units down when positive.
    pub fn pan(&mut self, canvas_dy: f32) {
        let pitch = row_rect(1).y - row_rect(0).y;
        self.wheel(canvas_dy / (pitch * ROWS_PER_NOTCH));
    }

    /// Where a tap at `p` goes (T03-072): a near miss of the list counts for its nearest row, up to `reach`
    /// canvas units. Not while a question or the name field is up.
    pub fn snap_tap(&self, p: Vec2, reach: f32) -> Vec2 {
        if self.confirm.is_some() || self.naming.is_some() {
            return p;
        }
        let shown = self.scroll..self.rows().min(self.scroll + visible());
        let rows = shown.map(|r| row_rect(r - self.scroll));
        crate::tap_snap::snap(p, reach, rows, &[Self::back_rect()])
    }

    fn row_at(&self, p: Vec2) -> Option<usize> {
        (self.scroll..self.rows().min(self.scroll + visible()))
            .find(|&r| row_rect(r - self.scroll).contains(p))
    }

    fn activate(&mut self, row: usize) -> Option<SlotCommand> {
        match (self.mode, row.checked_sub(self.offset())) {
            (SlotMode::Save, None) => {
                let name = self.default_name.clone();
                self.naming = Some(Naming {
                    entry: NameEntry::new(&name, &name),
                    over: None,
                });
                None
            }
            (SlotMode::Save | SlotMode::Players | SlotMode::Levels, Some(entry))
                if entry < self.entries.len() =>
            {
                // The original's "Overwrite?" opens on "yes"; our own "Throw out?" on "no".
                let yes = self.mode != SlotMode::Players;
                self.confirm = Some(Confirm { entry, yes });
                None
            }
            (SlotMode::Load | SlotMode::Movies | SlotMode::Demos | SlotMode::Mods, Some(entry)) => {
                self.entries
                    .get(entry)
                    .map(|e| SlotCommand::Load(e.file.clone()))
            }
            _ => None,
        }
    }

    fn answer(&mut self, yes: bool) -> Option<SlotCommand> {
        let confirm = self.confirm.take()?;
        if yes && matches!(self.mode, SlotMode::Players | SlotMode::Levels) {
            let file = self.entries[confirm.entry].file.clone();
            return Some(SlotCommand::Load(file));
        }
        if yes {
            // The original asks for the name next, with the old one in the field.
            let old = &self.entries[confirm.entry].name;
            self.naming = Some(Naming {
                entry: NameEntry::new(old, old),
                over: Some(confirm.entry),
            });
        }
        None
    }

    /// Typing, for the "Enter name" popup; anything else goes to [`SlotScreen::handle`].
    pub fn handle_typing(&mut self, input: WizardInput) -> Option<SlotCommand> {
        let Some(naming) = &mut self.naming else {
            return match input {
                WizardInput::Ui(input) => self.handle(input),
                _ => None,
            };
        };
        match naming.entry.handle(input) {
            NameAnswer::Open => None,
            NameAnswer::Cancelled => {
                self.naming = None;
                None
            }
            NameAnswer::Accepted(name) => {
                let over = naming.over;
                self.naming = None;
                Some(match over {
                    None => SlotCommand::SaveNew(name),
                    Some(i) => SlotCommand::Overwrite(self.entries[i].file.clone(), name),
                })
            }
        }
    }

    /// React to one input.
    pub fn handle(&mut self, input: UiInput) -> Option<SlotCommand> {
        let command = self.handle_list(input);
        if command == Some(SlotCommand::Back)
            && let Some(parent) = self.parent.take()
        {
            *self = *parent;
            return None;
        }
        command
    }

    /// Show `entries` as a page below the present list, which "back" returns to.
    pub fn open_sub(&mut self, entries: Vec<SlotEntry>) {
        let sub = Self::new(self.mode, entries);
        let mut parent = std::mem::replace(self, sub);
        parent.pressed = None;
        self.parent = Some(Box::new(parent));
    }

    fn handle_list(&mut self, input: UiInput) -> Option<SlotCommand> {
        if matches!(input, UiInput::Nav(_) | UiInput::PointerPressed(_)) {
            self.message = None;
        }
        if self.naming.is_some() {
            return self.handle_typing(WizardInput::Ui(input));
        }
        if let Some(confirm) = self.confirm {
            return self.handle_question(confirm, input);
        }
        match input {
            UiInput::Nav(NavInput::Back) => return Some(SlotCommand::Back),
            UiInput::Nav(NavInput::Activate) => return self.activate(self.focus),
            UiInput::Nav(NavInput::Down) => self.step(1),
            UiInput::Nav(NavInput::Up) => self.step(-1),
            UiInput::Nav(side @ (NavInput::Left | NavInput::Right))
                if self.mode == SlotMode::Mods =>
            {
                let later = side == NavInput::Right;
                return self
                    .focused()
                    .map(|e| SlotCommand::Move(e.file.clone(), later));
            }
            UiInput::Nav(NavInput::Right) => self.set_focus(self.focus + visible() - 1),
            UiInput::Nav(NavInput::Left) => {
                self.set_focus(self.focus.saturating_sub(visible() - 1));
            }
            UiInput::PointerMoved(p) => {
                if let Some(row) = self.row_at(p) {
                    self.focus = row;
                }
            }
            UiInput::PointerPressed(p) => {
                self.pressed = if Self::back_rect().contains(p) {
                    Some(Pressed::Back)
                } else {
                    self.row_at(p).map(Pressed::Row)
                };
                if let Some(Pressed::Row(row)) = self.pressed {
                    self.focus = row;
                }
            }
            UiInput::PointerReleased(p) => match self.pressed.take() {
                Some(Pressed::Row(row)) if self.row_at(p) == Some(row) => {
                    return self.activate(row);
                }
                Some(Pressed::Back) if Self::back_rect().contains(p) => {
                    return Some(SlotCommand::Back);
                }
                _ => {}
            },
        }
        None
    }

    fn handle_question(&mut self, confirm: Confirm, input: UiInput) -> Option<SlotCommand> {
        let (yes, no) = confirm_rects();
        let target = |p: Vec2| {
            if yes.contains(p) {
                Some(Pressed::Yes)
            } else if no.contains(p) {
                Some(Pressed::No)
            } else {
                None
            }
        };
        match input {
            // The original's popups swallow "back": only a button answers.
            UiInput::Nav(NavInput::Back) => {}
            UiInput::Nav(NavInput::Activate) => return self.answer(confirm.yes),
            UiInput::Nav(_) => {
                self.confirm = Some(Confirm {
                    yes: !confirm.yes,
                    ..confirm
                })
            }
            UiInput::PointerMoved(p) => {
                if let Some(hit) = target(p) {
                    self.confirm = Some(Confirm {
                        yes: hit == Pressed::Yes,
                        ..confirm
                    });
                }
            }
            UiInput::PointerPressed(p) => self.pressed = target(p),
            UiInput::PointerReleased(p) => {
                let pressed = self.pressed.take();
                if pressed.is_some() && pressed == target(p) {
                    return self.answer(pressed == Some(Pressed::Yes));
                }
            }
        }
        None
    }

    /// What to draw.
    pub fn view(&self) -> SlotView<'_> {
        let new_slot = self.mode == SlotMode::Save;
        let rows = (self.scroll..self.rows().min(self.scroll + visible()))
            .map(|row| {
                let (label, right) = match row.checked_sub(self.offset()) {
                    None => ("NEW SAVE".to_string(), String::new()),
                    Some(i) => (self.entries[i].name.clone(), self.entries[i].age.clone()),
                };
                RowView {
                    rect: row_rect(row - self.scroll),
                    label,
                    right,
                    focused: row == self.focus,
                }
            })
            .collect();
        let (yes, no) = confirm_rects();
        SlotView {
            mode: self.mode,
            rows,
            more_above: self.scroll > 0,
            more_below: self.scroll + visible() < self.rows(),
            detail: self
                .focused()
                .filter(|_| self.rows() > usize::from(new_slot))
                .filter(|_| self.mode != SlotMode::Players),
            message: self.message.as_deref().or(self.note.as_deref()),
            naming: self.naming.as_ref().map(|n| n.entry.view()),
            confirm: self.confirm.map(|c| ConfirmView {
                yes,
                no,
                yes_focused: c.yes,
                name: self.entries[c.entry].name.clone(),
            }),
        }
    }

    /// The screen on the placeholder skin (a game without data): a caption, the rows and the question.
    pub fn draw(&self, out: &mut DrawList) {
        let view = self.view();
        let caption = match self.mode {
            SlotMode::Save => "Save game",
            SlotMode::Load => "Load game",
            SlotMode::Movies => "Movies",
            SlotMode::Demos => "Play demos",
            SlotMode::Mods => "Mods",
            SlotMode::Players => "Players",
            SlotMode::Levels => "Select level",
        };
        let text = |out: &mut DrawList, pos: Vec2, text: String, size: f32, align| {
            out.texts.push(TextRun {
                pos,
                text: Cow::Owned(text),
                size,
                color: theme::TEXT,
                align,
                wrap: None,
                spans: Vec::new(),
            });
        };
        let top = Vec2 {
            x: CANVAS_W / 2.0,
            y: 40.0,
        };
        text(out, top, caption.to_string(), 56.0, TextAlign::Center);
        if view.rows.is_empty() {
            let at = Vec2 { x: 200.0, y: 140.0 };
            text(
                out,
                at,
                self.mode.nothing().to_string(),
                32.0,
                TextAlign::Left,
            );
        }
        for row in &view.rows {
            let color = if row.focused {
                theme::FOCUSED
            } else {
                theme::IDLE
            };
            out.quads.push(Quad {
                rect: row.rect,
                color,
            });
            let at = Vec2 {
                x: row.rect.x + 12.0,
                y: row.rect.y + 6.0,
            };
            text(out, at, row.label.clone(), 28.0, TextAlign::Left);
            let at = Vec2 {
                x: row.rect.x + row.rect.w - 12.0,
                ..at
            };
            text(out, at, row.right.clone(), 22.0, TextAlign::Right);
        }
        if let Some(entry) = view.detail {
            let at = Vec2 {
                x: 1400.0,
                y: 300.0,
            };
            text(out, at, entry.level.clone(), 32.0, TextAlign::Center);
            let at = Vec2 { y: 350.0, ..at };
            text(out, at, entry.date.clone(), 24.0, TextAlign::Center);
        }
        if let Some(message) = view.message {
            let at = Vec2 {
                x: CANVAS_W / 2.0,
                y: 900.0,
            };
            text(out, at, message.to_string(), 28.0, TextAlign::Center);
        }
        if let Some(ask) = view.confirm {
            let at = Vec2 {
                x: CANVAS_W / 2.0,
                y: 640.0,
            };
            text(
                out,
                at,
                match self.mode {
                    SlotMode::Players => format!("Throw {} out?", ask.name),
                    SlotMode::Levels => format!("Vote for {}?", ask.name),
                    _ => format!("Overwrite {}?", ask.name),
                },
                40.0,
                TextAlign::Center,
            );
            for (rect, label, focused) in [
                (ask.yes, "Yes", ask.yes_focused),
                (ask.no, "No", !ask.yes_focused),
            ] {
                let color = if focused { theme::FOCUSED } else { theme::IDLE };
                out.quads.push(Quad { rect, color });
                let at = Vec2 {
                    x: rect.x + rect.w / 2.0,
                    y: rect.y + 6.0,
                };
                text(out, at, label.to_string(), 28.0, TextAlign::Center);
            }
        }
        if let Some(name) = view.naming {
            let at = Vec2 {
                x: CANVAS_W / 2.0,
                y: 560.0,
            };
            text(out, at, name.title.to_string(), 40.0, TextAlign::Center);
            let shown = crate::data_wizard::field_view(&name.text, name.cursor, true);
            let at = Vec2 { y: 640.0, ..at };
            text(out, at, shown, 36.0, TextAlign::Center);
        }
    }

    /// The "back" entry of the button bar, for the pointer.
    pub fn back_rect() -> Rect {
        crate::side_actions::bar_back(crate::side_actions::BAR_LEFT)
    }
}

#[cfg(test)]
#[path = "slot_screen_tests.rs"]
mod tests;
