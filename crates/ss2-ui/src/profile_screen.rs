//! The player profile list (T10-094): the screen the original shows after "Single Player", its rows being the
//! profiles, with the popups to make a new profile, change a profile's name and delete one (`CMSProfileSelection`,
//! `CMSCreateNewProfile`, `CMSChangeName`).
//!
//! The screen only holds the names, the focus and the popups; the host keeps the profiles (their folders), draws
//! [`ProfileScreen::view`] with [`crate::menu_skin::MenuSkin::draw_profiles`] and acts on the [`ProfileCommand`]
//! that [`ProfileScreen::handle`] returns. The name checks are the original's: an empty name is too short and a
//! name that is taken is refused, each with its own message in an "OK" popup, after which the name is asked for
//! again as it was typed.
//!
//! ```
//! use ss2_core::input::NavInput;
//! use ss2_ui::UiInput;
//! use ss2_ui::profile_screen::{ProfileCommand, ProfileScreen};
//!
//! let mut screen = ProfileScreen::new(vec!["Serious Sam".to_string()], 0);
//! assert_eq!(
//!     screen.handle(UiInput::Nav(NavInput::Activate)),
//!     Some(ProfileCommand::Choose(0))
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
use crate::notice::{Notice, NoticeView};
use crate::profile_hub::{self, HubLink, HubRow};
use crate::question::{Answer, Asked, Question, QuestionView};
use crate::side_actions::Side;
use crate::slot_screen::RowView;
use crate::theme;

/// Canvas units per unit of the original's 640 by 480 screen, across and down.
const SX: f32 = CANVAS_W / 640.0;
const SY: f32 = CANVAS_H / 480.0;

/// Rows in view (the list gadget of the original is 272 units high).
pub const VISIBLE_ROWS: usize = 11;
/// Rows the list moves per wheel notch.
const ROWS_PER_NOTCH: f32 = 2.0;
/// The most profiles (the original's console variable `plp_iMaxPlayerProfiles` is 4 on its console and not seen on PC).
pub const MAX_PROFILES: usize = 64;

/// The names the original proposes for a new player, in its order; after them it counts "Serious Sam 1", "Serious Sam 2", ...
const PROPOSALS: [&str; 9] = [
    "Serious Sam",
    "Serious Sammy",
    "Groovy Gregory",
    "Fast Finger Freddy",
    "Pirate Pete",
    "King Kim",
    "Santa Sam",
    "Stainless Steve",
    "Meesterious Mia",
];

/// The caption of the screen that makes a profile (`CreateNewProfile.lblCaption`).
pub const NEW_TITLE: &str = "NEW PROFILE";
/// The caption of the screen that renames one (`ChangeName.lblCaption`).
pub const RENAME_TITLE: &str = "CHANGE NAME";

/// Why a name or a profile was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileProblem {
    /// Nothing typed.
    TooShort,
    /// Another profile has the name.
    Duplicate,
    /// No room for one more profile.
    TooMany,
    /// The profile could not be written.
    Failed,
    /// The first profile holds the saves and settings the game had before profiles, which a delete would take away.
    Kept,
}

impl ProfileProblem {
    /// What the popup says (`ETRSProfile.*` of the original where it has the text).
    pub fn message(self) -> &'static str {
        match self {
            ProfileProblem::TooShort => "Player name is too short. Please type in valid name.",
            ProfileProblem::Duplicate => {
                "Player name is already used. Please type in another name."
            }
            ProfileProblem::TooMany => {
                "You have reached the maximum number of players. You must delete a player before you can make another."
            }
            ProfileProblem::Failed => "Unable to create player. Please type in another name.",
            ProfileProblem::Kept => {
                "This player keeps the saves and settings you had before players existed, so it cannot be deleted."
            }
        }
    }
}

/// `name` as a player's name: its spaces trimmed, not empty, and not the name of another profile (`own` is the
/// profile being renamed, which may keep its name or change its capitals).
///
/// # Errors
/// [`ProfileProblem::TooShort`] or [`ProfileProblem::Duplicate`].
pub fn check_name(
    name: &str,
    names: &[String],
    own: Option<usize>,
) -> Result<String, ProfileProblem> {
    let name = name.trim();
    if name.is_empty() {
        return Err(ProfileProblem::TooShort);
    }
    let lower = name.to_lowercase();
    let taken = names
        .iter()
        .enumerate()
        .any(|(i, n)| Some(i) != own && n.trim().to_lowercase() == lower);
    if taken {
        Err(ProfileProblem::Duplicate)
    } else {
        Ok(name.to_string())
    }
}

/// The name offered for a new profile: the first of the original's nine that is free, then "Serious Sam" and a number.
pub fn next_name(names: &[String]) -> String {
    let free = |candidate: &str| check_name(candidate, names, None).is_ok();
    PROPOSALS
        .iter()
        .map(|n| (*n).to_string())
        .chain((1..).map(|i| format!("Serious Sam {i}")))
        .find(|n| free(n))
        .unwrap_or_default()
}

/// What the host must do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProfileCommand {
    /// Play as this profile (an index into the names): the single player screen follows.
    Choose(usize),
    /// Make a profile with this name (checked: not empty, not taken, room for it).
    Create(String),
    /// Give profile `.0` the name `.1` (checked).
    Rename(usize, String),
    /// Delete this profile (the player said yes).
    Delete(usize),
    /// A link of the page of the player's settings that opens a page of its own (T10-095): the host shows it. The link that changes the name is the
    /// screen's own popup and gives [`ProfileCommand::Rename`].
    Open(HubLink),
    /// Close the screen.
    Back,
}

/// Which name a naming popup is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    New,
    Rename(usize),
}

/// The popup over the list, if one is up.
#[derive(Clone, Debug)]
enum Popup {
    Naming {
        entry: NameEntry,
        target: Target,
    },
    Asking {
        asked: Asked,
        index: usize,
    },
    Notice {
        notice: Notice,
        /// The name to ask for again once the message is answered.
        retry: Option<(Target, String)>,
    },
}

/// Where the pointer was pressed, until it is released.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pressed {
    Back,
    Row(usize),
    Side(Side),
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

/// Where visible row `slot` is (the list gadget of `cmsprofileselection` starts at 47, 113 and is 546 wide).
fn row_rect(slot: usize) -> Rect {
    let first = stretched(47.0, 113.0, 546.0, 23.0);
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

/// The "back" entry of the button bar, for the pointer.
pub fn back_rect() -> Rect {
    crate::side_actions::bar_back(crate::side_actions::BAR_LEFT)
}

/// The state of the profile list.
#[derive(Clone, Debug)]
pub struct ProfileScreen {
    names: Vec<String>,
    /// The profile in use now.
    active: usize,
    /// The one that cannot be deleted.
    kept: Option<usize>,
    focus: usize,
    scroll: usize,
    popup: Option<Popup>,
    pressed: Option<Pressed>,
    wheel_rest: f32,
    /// Whether choosing a profile opens the page of its settings ("Profile Settings" of the main menu) rather than the single player screen (T10-095).
    for_settings: bool,
    /// The page of the player's settings, with the focused link, while it is up over the list.
    hub: Option<usize>,
    /// The page of settings was opened by itself (from the in-game menu): Back leaves the screen.
    hub_only: bool,
    /// "Delete" was clicked in the bar: the next profile clicked is the one to delete.
    deleting: bool,
}

/// Everything a skin needs to draw the screen.
#[derive(Clone, Debug)]
pub struct ProfileView {
    /// The rows in view: the profiles, then "NEW PROFILE".
    pub rows: Vec<RowView>,
    /// Rows above and below the ones in view.
    pub more_above: bool,
    /// See `more_above`.
    pub more_below: bool,
    /// The name popup, if it is up.
    pub naming: Option<NameView>,
    /// The delete question, if it is asked.
    pub question: Option<QuestionView>,
    /// The "OK" message, if there is one.
    pub notice: Option<NoticeView>,
    /// The page of the player's settings (T10-095): when there is one it is drawn in place of the list.
    pub hub: Option<Vec<HubRow>>,
    /// The screen waits for a click on the profile to delete, which its caption asks for.
    pub deleting: bool,
}

impl ProfileScreen {
    /// A screen over `names`, the one at `active` in use; the focus starts on it.
    pub fn new(names: Vec<String>, active: usize) -> Self {
        let mut screen = Self {
            names,
            active,
            kept: None,
            focus: 0,
            scroll: 0,
            popup: None,
            pressed: None,
            wheel_rest: 0.0,
            for_settings: false,
            hub: None,
            hub_only: false,
            deleting: false,
        };
        screen.set_focus(active);
        screen
    }

    /// A list whose choice opens the page of that profile's settings (T10-095), the way the original's "Profile Settings" does.
    pub fn for_settings(names: Vec<String>, active: usize) -> Self {
        Self {
            for_settings: true,
            ..Self::new(names, active)
        }
    }

    /// Whether the choice of a profile opens the page of its settings ([`ProfileScreen::for_settings`]).
    pub fn is_for_settings(&self) -> bool {
        self.for_settings
    }

    /// Show the page of the player's settings over the list, the focus on its first link.
    pub fn open_settings(&mut self) {
        self.deleting = false;
        self.pressed = None;
        self.hub = Some(0);
    }

    /// The page of the player's settings by itself, as the in-game menu opens it: there is no list behind it, so Back leaves
    /// the screen (the profile in play is not changed in the middle of a level).
    pub fn open_settings_only(&mut self) {
        self.hub_only = true;
        self.open_settings();
    }

    /// Back on the page of settings: to the list, or out when the page was opened by itself.
    fn leave_settings(&mut self) -> Option<ProfileCommand> {
        if self.hub_only {
            return Some(ProfileCommand::Back);
        }
        self.hub = None;
        None
    }

    /// Whether the page of the player's settings is up.
    pub fn in_settings(&self) -> bool {
        self.hub.is_some()
    }

    /// Say something in an "OK" popup (a link that has nothing to open).
    pub fn show_message(&mut self, text: &str) {
        self.popup = Some(Popup::Notice {
            notice: Notice::new(text),
            retry: None,
        });
    }

    /// The profile that a delete must not take (the first, with the saves the game had before profiles).
    pub fn set_kept(&mut self, index: Option<usize>) {
        self.kept = index;
    }

    /// New names after the host made, renamed or deleted a profile; the focus goes to row `focus`.
    pub fn set_profiles(&mut self, names: Vec<String>, active: usize, focus: usize) {
        self.names = names;
        self.active = active;
        self.popup = None;
        self.deleting = false;
        self.set_focus(focus);
    }

    /// The names, in the rows' order.
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// Whether the name popup is up (the keyboard then types).
    pub fn naming(&self) -> bool {
        matches!(self.popup, Some(Popup::Naming { .. }))
    }

    /// Whether any popup is up.
    pub fn popup_open(&self) -> bool {
        self.popup.is_some()
    }

    /// The focused row, for the sound of moving it.
    pub fn focus(&self) -> usize {
        self.hub.unwrap_or(self.focus)
    }

    fn rows(&self) -> usize {
        self.names.len() + 1
    }

    fn max_scroll(&self) -> usize {
        self.rows().saturating_sub(visible())
    }

    fn set_focus(&mut self, row: usize) {
        self.focus = row.min(self.rows() - 1);
        if self.focus < self.scroll {
            self.scroll = self.focus;
        } else if self.focus >= self.scroll + visible() {
            self.scroll = self.focus + 1 - visible();
        }
    }

    fn step(&mut self, dir: isize) {
        let n = self.rows() as isize;
        self.set_focus((self.focus as isize + dir).rem_euclid(n) as usize);
    }

    /// Scroll by a mouse wheel or trackpad: `lines` notches, positive up the list.
    pub fn wheel(&mut self, lines: f32) {
        if !lines.is_finite() || self.popup.is_some() || self.hub.is_some() {
            return;
        }
        self.wheel_rest -= lines * ROWS_PER_NOTCH;
        let rows = self.wheel_rest.trunc();
        self.wheel_rest -= rows;
        self.scroll =
            (self.scroll as isize + rows as isize).clamp(0, self.max_scroll() as isize) as usize;
    }

    /// Whether a finger's drag scrolls the list (T03-146): not while a popup or a player's page is over it. The popup's own
    /// buttons are pressed with a thumb that may roll, and a drag that began on YES must not become a scroll that cancels it.
    pub fn scrollable(&self) -> bool {
        self.popup.is_none() && self.hub.is_none()
    }

    /// Scroll by a finger dragging the list (T03-051): the rows follow it, `canvas_dy` canvas units down when positive.
    pub fn pan(&mut self, canvas_dy: f32) {
        let pitch = row_rect(1).y - row_rect(0).y;
        self.wheel(canvas_dy / (pitch * ROWS_PER_NOTCH));
    }

    /// Where a tap at `p` goes (T03-072): a near miss of the list counts for its nearest row, up to `reach`
    /// canvas units. Not while a popup or a player's page is up.
    pub fn snap_tap(&self, p: Vec2, reach: f32) -> Vec2 {
        if self.popup.is_some() || self.hub.is_some() {
            return p;
        }
        let shown = self.scroll..self.rows().min(self.scroll + visible());
        let rows = shown.map(|r| row_rect(r - self.scroll));
        crate::tap_snap::snap(p, reach, rows, &[back_rect()])
    }

    fn row_at(&self, p: Vec2) -> Option<usize> {
        (self.scroll..self.rows().min(self.scroll + visible()))
            .find(|&r| row_rect(r - self.scroll).contains(p))
    }

    /// Say why something did not work, in an "OK" popup.
    pub fn show_problem(&mut self, problem: ProfileProblem) {
        self.popup = Some(Popup::Notice {
            notice: Notice::new(problem.message()),
            retry: None,
        });
    }

    /// A side action of the list's button bar by the pad's button: new, or delete the focused profile.
    pub fn side(&mut self, side: Side) {
        match side {
            Side::First => self.begin_new(),
            Side::Second => self.begin_delete(),
        }
    }

    /// The same by a click in the bar. On its way there the pointer has crossed other rows and moved the focus, so
    /// "delete" asks for the profile to click next.
    fn click_side(&mut self, side: Side) {
        match side {
            Side::First => self.begin_new(),
            Side::Second => self.deleting = !self.deleting,
        }
    }

    /// Ask for the name of a new profile (the "new profile" key and row).
    pub fn begin_new(&mut self) {
        if self.popup.is_some() || self.hub.is_some() {
            return;
        }
        if self.names.len() >= MAX_PROFILES {
            self.show_problem(ProfileProblem::TooMany);
            return;
        }
        let name = next_name(&self.names);
        self.ask_name(Target::New, &name);
    }

    /// Ask for the new name of the focused profile.
    pub fn begin_rename(&mut self) {
        self.rename(self.focus);
    }

    /// Ask for the new name of profile `index`.
    fn rename(&mut self, index: usize) {
        if self.popup.is_some() {
            return;
        }
        if let Some(name) = self.names.get(index).cloned() {
            self.ask_name(Target::Rename(index), &name);
        }
    }

    /// Ask whether to delete the focused profile.
    pub fn begin_delete(&mut self) {
        if self.popup.is_some() || self.hub.is_some() || self.focus >= self.names.len() {
            return;
        }
        if Some(self.focus) == self.kept {
            self.show_problem(ProfileProblem::Kept);
            return;
        }
        self.popup = Some(Popup::Asking {
            asked: Asked::new(Question::DeleteProfile),
            index: self.focus,
        });
    }

    fn ask_name(&mut self, target: Target, preset: &str) {
        let title = match target {
            Target::New => NEW_TITLE,
            Target::Rename(_) => RENAME_TITLE,
        };
        self.popup = Some(Popup::Naming {
            entry: NameEntry::titled(title, preset),
            target,
        });
    }

    fn activate(&mut self, row: usize) -> Option<ProfileCommand> {
        if std::mem::take(&mut self.deleting) && row < self.names.len() {
            self.set_focus(row);
            self.begin_delete();
            return None;
        }
        if row < self.names.len() {
            Some(ProfileCommand::Choose(row))
        } else {
            self.begin_new();
            None
        }
    }

    /// Typing, for the name popup; anything else goes to [`ProfileScreen::handle`].
    pub fn handle_typing(&mut self, input: WizardInput) -> Option<ProfileCommand> {
        let Some(Popup::Naming { entry, target }) = &mut self.popup else {
            return match input {
                WizardInput::Ui(input) => self.handle(input),
                _ => None,
            };
        };
        let target = *target;
        match entry.handle(input) {
            NameAnswer::Open => None,
            NameAnswer::Cancelled => {
                self.popup = None;
                None
            }
            NameAnswer::Accepted(typed) => {
                let own = match target {
                    Target::New => None,
                    Target::Rename(i) => Some(i),
                };
                match check_name(&typed, &self.names, own) {
                    Ok(name) => {
                        self.popup = None;
                        match target {
                            Target::New => Some(ProfileCommand::Create(name)),
                            Target::Rename(i) if self.names.get(i) == Some(&name) => None,
                            Target::Rename(i) => Some(ProfileCommand::Rename(i, name)),
                        }
                    }
                    Err(problem) => {
                        self.popup = Some(Popup::Notice {
                            notice: Notice::new(problem.message()),
                            retry: Some((target, typed)),
                        });
                        None
                    }
                }
            }
        }
    }

    /// One input on the page of the player's settings, `focus` being the focused link.
    fn handle_settings(&mut self, focus: usize, input: UiInput) -> Option<ProfileCommand> {
        let links = profile_hub::LINKS.len();
        let open = |screen: &mut Self, i: usize| match profile_hub::LINKS.get(i) {
            Some(HubLink::ChangeName) => {
                screen.rename(screen.active);
                None
            }
            Some(&link) => Some(ProfileCommand::Open(link)),
            None => None,
        };
        match input {
            UiInput::Nav(NavInput::Back) => return self.leave_settings(),
            UiInput::Nav(NavInput::Activate) => return open(self, focus),
            UiInput::Nav(NavInput::Down) => self.hub = Some((focus + 1) % links),
            UiInput::Nav(NavInput::Up) => self.hub = Some((focus + links - 1) % links),
            UiInput::Nav(NavInput::Left | NavInput::Right) => {}
            UiInput::PointerMoved(p) => {
                if let Some(i) = profile_hub::link_at(p) {
                    self.hub = Some(i);
                }
            }
            UiInput::PointerPressed(p) => {
                self.pressed = if back_rect().contains(p) {
                    Some(Pressed::Back)
                } else {
                    profile_hub::link_at(p).map(Pressed::Row)
                };
                if let Some(Pressed::Row(i)) = self.pressed {
                    self.hub = Some(i);
                }
            }
            UiInput::PointerReleased(p) => match self.pressed.take() {
                Some(Pressed::Row(i)) if profile_hub::link_at(p) == Some(i) => {
                    return open(self, i);
                }
                Some(Pressed::Back) if back_rect().contains(p) => return self.leave_settings(),
                _ => {}
            },
        }
        None
    }

    /// React to one input.
    pub fn handle(&mut self, input: UiInput) -> Option<ProfileCommand> {
        match &mut self.popup {
            Some(Popup::Naming { .. }) => return self.handle_typing(WizardInput::Ui(input)),
            Some(Popup::Notice { notice, retry }) => {
                if notice.handle(input) {
                    let retry = retry.take();
                    self.popup = None;
                    if let Some((target, typed)) = retry {
                        self.ask_name(target, &typed);
                    }
                }
                return None;
            }
            Some(Popup::Asking { asked, index }) => {
                let index = *index;
                return match asked.handle(input) {
                    Answer::Open => None,
                    Answer::No => {
                        self.popup = None;
                        None
                    }
                    Answer::Yes => {
                        self.popup = None;
                        Some(ProfileCommand::Delete(index))
                    }
                };
            }
            None => {}
        }
        if let Some(focus) = self.hub {
            return self.handle_settings(focus, input);
        }
        match input {
            UiInput::Nav(NavInput::Back) if self.deleting => self.deleting = false,
            UiInput::Nav(NavInput::Back) => return Some(ProfileCommand::Back),
            UiInput::Nav(NavInput::Activate) => return self.activate(self.focus),
            UiInput::Nav(NavInput::Down) => self.step(1),
            UiInput::Nav(NavInput::Up) => self.step(-1),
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
                self.pressed = if back_rect().contains(p) {
                    Some(Pressed::Back)
                } else {
                    (self.row_at(p).map(Pressed::Row)).or(Side::at(p).map(Pressed::Side))
                };
                if let Some(Pressed::Row(row)) = self.pressed {
                    self.focus = row;
                }
            }
            UiInput::PointerReleased(p) => match self.pressed.take() {
                Some(Pressed::Row(row)) if self.row_at(p) == Some(row) => {
                    return self.activate(row);
                }
                Some(Pressed::Back) if back_rect().contains(p) => {
                    return Some(ProfileCommand::Back);
                }
                Some(Pressed::Side(side)) if Side::at(p) == Some(side) => self.click_side(side),
                _ => {}
            },
        }
        None
    }

    /// What to draw.
    pub fn view(&self) -> ProfileView {
        let rows = (self.scroll..self.rows().min(self.scroll + visible()))
            .map(|row| {
                let (label, right) = match self.names.get(row) {
                    Some(name) if row == self.active => (name.clone(), "IN USE".to_string()),
                    Some(name) => (name.clone(), String::new()),
                    None => ("NEW PROFILE".to_string(), String::new()),
                };
                RowView {
                    rect: row_rect(row - self.scroll),
                    label,
                    right,
                    focused: row == self.focus,
                }
            })
            .collect();
        let (mut naming, mut question, mut notice) = (None, None, None);
        match &self.popup {
            Some(Popup::Naming { entry, .. }) => naming = Some(entry.view()),
            Some(Popup::Asking { asked, .. }) => question = Some(asked.view()),
            Some(Popup::Notice { notice: n, .. }) => notice = Some(n.view()),
            None => {}
        }
        ProfileView {
            rows: if self.hub.is_some() { Vec::new() } else { rows },
            more_above: self.hub.is_none() && self.scroll > 0,
            more_below: self.hub.is_none() && self.scroll + visible() < self.rows(),
            naming,
            question,
            notice,
            hub: self.hub.map(profile_hub::rows),
            deleting: self.deleting,
        }
    }

    /// The screen on the placeholder skin (a game without data): a caption and the rows.
    pub fn draw(&self, out: &mut DrawList) {
        let view = self.view();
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
        let caption = if view.hub.is_some() {
            "Profile settings"
        } else {
            "Profile selection"
        };
        text(out, top, caption.to_string(), 56.0, TextAlign::Center);
        for row in view.hub.iter().flatten() {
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
                x: row.rect.x + row.rect.w / 2.0,
                y: row.rect.y + 4.0,
            };
            text(out, at, row.label.to_string(), 28.0, TextAlign::Center);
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
    }
}

#[cfg(test)]
#[path = "profile_screen_tests.rs"]
mod tests;
