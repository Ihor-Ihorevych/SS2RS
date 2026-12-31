//! The **options screen** the player sees (roadmap T04-052): a [`SettingsScreen`] (tabs of rows, pending edits, the "keep these settings?" countdown) drawn with the
//! placeholder theme and driven with the menu's inputs.
//!
//! The panel owns no settings: the host (`ss2-app`) builds the screen from the real ones (`ss2_game::settings::build_screen_without`), hands it to
//! [`Menu::set_options_panel`](crate::Menu::set_options_panel) when the menu says [`MenuCommand::OpenOptions`](crate::MenuCommand::OpenOptions), and reads the applied values
//! back whenever the menu says [`MenuCommand::OptionsApplied`](crate::MenuCommand::OptionsApplied).
//!
//! **What applies when.** An edit of an ordinary row is applied at once (a volume is heard, the quality is seen), together with every other ordinary row still
//! pending. A *risky* row (the window mode and the resolution: [`RowSpec::risky`](crate::settings_model::RowSpec::risky)) stays pending, marked with a star, until the player chooses **Apply**; applying it
//! opens the countdown: the new values are in force, **Enter** keeps them, **Esc** or the end of the time puts the old ones back. **Defaults** puts every row at its
//! default and applies it the same way. **Back** leaves; with the pages of a hub, edits still pending first ask "A change has been detected. Do you want to apply these settings now?" (Yes applies them, No drops them, and either way the page is left), as the original's video page does. **Apply** and **Defaults** first ask "Apply these settings (this might take a while)?" and "Restore default settings?" (Yes does it, No drops the pending edits for Apply and does nothing for Defaults).
//!
//! **Focus.** One focus walks the tab strip, the rows of the tab and the buttons below them (up and down); left and right change a tab, a row's value or the button.
//! Everything is reachable with the six [`NavInput`]s, so a keyboard, a gamepad and the stick all work, and the pointer can click any of it.

use std::borrow::Cow;

use ss2_core::input::NavInput;

use crate::draw::{DrawList, Quad, TextAlign, TextRun};
use crate::finger;
use crate::geometry::{CANVAS_H, CANVAS_W, Rect, Vec2};
use crate::menu::UiInput;
use crate::options_hub::OptionsHub;
use crate::question::{Answer, Asked, QuestionView};
use crate::settings_model::{Nav, RowKind, RowView, SettingsScreen};
use crate::theme;

/// Top of the title.
const TITLE_Y: f32 = 50.0;
/// Top and height of the tab strip.
const TABS_Y: f32 = 160.0;
const TABS_H: f32 = 56.0;
/// Width of a tab and the gap between two.
const TAB_W: f32 = 250.0;
const TAB_GAP: f32 = 10.0;
/// First row, row size, gap, and how many rows fit above the buttons.
const ROWS_Y: f32 = 240.0;
const ROW_W: f32 = 1100.0;
const ROW_H: f32 = 52.0;
const ROW_GAP: f32 = 6.0;
/// The buttons under the rows.
const FOOTER_Y: f32 = 930.0;
const FOOTER_H: f32 = 60.0;
const FOOTER_W: f32 = 240.0;
const FOOTER_GAP: f32 = 20.0;
const LABELS: [&str; 3] = ["Apply", "Defaults", "Back"];
/// The width of the rows and the tab strip in the original's look (the width of its list screens).
const ORIGINAL_ROW_W: f32 = 531.0 * SX;
/// Where the original's rows begin and how far apart they are, canvas units.
const ORIGINAL_ROWS_TOP: f32 = 124.0 * SY;
const ORIGINAL_PITCH: f32 = 22.0 * SY;
/// The line the buttons under a page's rows are centred on for a finger (the original's are at 839).
const TOUCH_FOOTER_MIDDLE: f32 = 820.0;
/// Where things sit inside a row, from its left edge.
const LABEL_X: f32 = 24.0;
const TRACK_X: f32 = 470.0;
const TRACK_W: f32 = 300.0;
const LEFT_ARROW_X: f32 = 800.0;
const VALUE_X: f32 = 900.0;
const RIGHT_ARROW_X: f32 = 1000.0;
/// A click left of this (from the row's left edge) steps down, right of it up; further left only focuses (a toggle flips).
const CLICK_DOWN_FROM: f32 = 720.0;
const CLICK_UP_FROM: f32 = 900.0;
const TEXT_SIZE: f32 = 32.0;
const TEXT_TOP: f32 = 9.0;
/// How many rows show at once; a longer tab scrolls with the focus.
pub(crate) const VISIBLE_ROWS: usize = 11;
/// The same in the original's look, whose rows are smaller but whose screen is shorter.
const ORIGINAL_VISIBLE_ROWS: usize = 10;
/// The original's screens are 640 by 480 units stretched to the canvas.
const SX: f32 = CANVAS_W / 640.0;
const SY: f32 = CANVAS_H / 480.0;
/// What the id of a key row of pad buttons starts with: while it waits, the host takes a button of the pad.
pub const PAD_ROW_PREFIX: &str = "key_pad_";

/// What a row shows while it waits for something to bind.
fn press_text(id: &str) -> &'static str {
    if id.starts_with(PAD_ROW_PREFIX) {
        "Press a button..."
    } else {
        "Press a key..."
    }
}

/// What separates the names of the keys of one row (`RowKind::Key`).
pub const KEY_SEPARATOR: &str = " / ";
/// How many keys of a row are kept: a newly captured key goes first and pushes the oldest out.
const KEYS_PER_ROW: usize = 2;

/// Where the focus is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    /// The tab strip.
    Tabs,
    /// A row of the current tab (the screen knows which).
    Row,
    /// One of the buttons under the rows.
    Footer(usize),
    /// An entry of the hub's page of links (see [`OptionsPanel::with_hub`]).
    Hub(usize),
}

/// What an input did to the settings, for the menu to report.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PanelOutcome {
    /// The applied values changed (an edit, Apply, Defaults, a countdown kept, or put back): the host reads them again.
    pub applied: bool,
    /// The player left the screen.
    pub close: bool,
    /// The player pressed Auto detect quality: the host tests the machine and answers with [`OptionsPanel::apply_auto_detect`].
    pub auto_detect: bool,
    /// The player pressed the host's own button of the page ([`OptionsPanel::with_host_button`]).
    pub host_button: bool,
}

impl PanelOutcome {
    const NONE: Self = Self {
        applied: false,
        close: false,
        auto_detect: false,
        host_button: false,
    };
    const APPLIED: Self = Self {
        applied: true,
        ..Self::NONE
    };
    const CLOSE: Self = Self {
        close: true,
        ..Self::NONE
    };
    const AUTO_DETECT: Self = Self {
        auto_detect: true,
        ..Self::NONE
    };
    const HOST_BUTTON: Self = Self {
        host_button: true,
        ..Self::NONE
    };
}

/// The options screen. See the module documentation.
#[derive(Clone, Debug)]
pub struct OptionsPanel {
    screen: SettingsScreen,
    slot: Slot,
    /// The first row of the tab that shows (a tab longer than [`VISIBLE_ROWS`] scrolls).
    scroll: usize,
    /// Whether the screen has the original's look and so its positions (`MenuSkin::draw`) rather than the placeholder's.
    original: bool,
    /// The key row waiting for a key (the host feeds the next key or button to [`OptionsPanel::capture`]).
    capturing: Option<String>,
    /// The text row being typed into and what is typed so far (the host feeds typed text, Backspace, Enter and Esc to [`OptionsPanel::edit_text`] and the
    /// methods after it).
    editing: Option<(String, String)>,
    /// The time of the last [`OptionsPanel::tick`], what applying and the countdown use.
    now: f32,
    /// The hub of pages in front of the rows, instead of the strip of tabs (T10-092).
    hub: Option<OptionsHub>,
    /// With a hub: the page that shows (while the focus is not on the hub's own links).
    page: usize,
    /// The open question (over a page left with edits waiting for Apply, or over the Apply and Defaults buttons), and what its answer does.
    asking: Option<(Asked, hub::Asking)>,
    /// After a "yes" that opened the keep-these-settings countdown: what to do once it is answered.
    after_confirm: Option<hub::Then>,
    /// The slider row the pointer is dragging along (set by a press on its track, ended by the release).
    dragging: Option<String>,
    /// The "Auto-detect quality" button of the page that has the row: the row and the value the host's detection chose for it (T10-142).
    auto_detect: Option<String>,
    /// The host's own button: the row whose page has it, and its label.
    host_button: Option<(String, String)>,
    /// The page the panel was opened straight on ([`OptionsPanel::open_direct`]): leaving that page leaves the screen, whatever page links to it.
    direct: Option<usize>,
    /// What a finger's drag left of a row.
    pan_rest: f32,
}

impl OptionsPanel {
    /// See [`crate::menu::Menu::load_option`].
    pub(crate) fn load(&mut self, id: &str, text: &str) {
        // A row the screen does not have or one that is locked stays as it is.
        let _ = self.screen.load(id, text);
    }

    /// A panel for `screen`, with the focus on its first tab.
    pub fn new(screen: SettingsScreen) -> Self {
        Self {
            screen,
            slot: Slot::Tabs,
            scroll: 0,
            original: false,
            capturing: None,
            editing: None,
            now: 0.0,
            hub: None,
            page: 0,
            asking: None,
            after_confirm: None,
            dragging: None,
            direct: None,
            auto_detect: None,
            pan_rest: 0.0,
            host_button: None,
        }
    }

    /// This panel stands where `old` stood (T10-193): the same page, row and scroll, and the edits that waited for Apply still wait. For a screen built again
    /// while the player is on it (the language changed, so the captions are written anew).
    pub fn take_place_of(&mut self, old: &OptionsPanel) {
        self.slot = old.slot;
        self.page = old.page;
        self.direct = old.direct;
        self.scroll = old.scroll;
        self.screen.select_tab(old.screen.tab());
        self.screen.focus_row(old.screen.focused());
        for change in old.screen.changed() {
            let _ = self.screen.set_text(&change.id, &change.to);
        }
        self.follow_focus();
    }

    /// Lay the screen out as the original's (`true`) or as the placeholder's; the host that draws it with `MenuSkin` says which.
    pub fn set_original(&mut self, original: bool) {
        self.original = original;
        self.follow_focus();
    }

    /// How many rows of a tab show at once.
    pub(crate) fn visible(&self) -> usize {
        if self.original {
            // With a finger the rows are as tall as it needs and the buttons stand higher: the rows between them (T03-106).
            match finger::press() {
                Some(press) if press > ORIGINAL_PITCH => {
                    (((self.touch_footer_top() - ORIGINAL_ROWS_TOP) / press).floor() as usize)
                        .clamp(2, ORIGINAL_VISIBLE_ROWS)
                }
                _ => ORIGINAL_VISIBLE_ROWS,
            }
        } else {
            VISIBLE_ROWS
        }
    }

    /// Where the buttons under the rows begin for a finger, canvas units: they are as tall as it needs around the
    /// line the original's stand on, moved up by a little, so that the line of hints under them stays clear.
    fn touch_footer_top(&self) -> f32 {
        TOUCH_FOOTER_MIDDLE - finger::press().unwrap_or(0.0) / 2.0
    }

    /// The row that waits for a key or button, if the player chose one to rebind. While it does, the host gives every key and button to
    /// [`OptionsPanel::capture`] instead of [`OptionsPanel::handle`].
    pub fn capturing(&self) -> Option<&str> {
        self.capturing.as_deref()
    }

    /// The text row being typed into, and what stands in it so far.
    pub fn editing(&self) -> Option<(&str, &str)> {
        self.editing
            .as_ref()
            .map(|(id, t)| (id.as_str(), t.as_str()))
    }

    /// Typed text while a text row is being edited: control characters are dropped and the row's limit holds.
    pub fn edit_text(&mut self, typed: &str) {
        let Some((id, buffer)) = self.editing.as_mut() else {
            return;
        };
        let max = match self.screen.row(id).map(|r| &r.kind) {
            Some(RowKind::Text { max }) => *max,
            _ => 0,
        };
        for c in typed.chars().filter(|c| !c.is_control()) {
            if buffer.chars().count() < max {
                buffer.push(c);
            }
        }
    }

    /// Backspace while a text row is being edited.
    pub fn edit_backspace(&mut self) {
        if let Some((_, buffer)) = self.editing.as_mut() {
            buffer.pop();
        }
    }

    /// Enter (`keep`) or Esc (not `keep`) while a text row is being edited: the text becomes the row's value and is applied, or is thrown away.
    pub fn edit_finish(&mut self, keep: bool) -> PanelOutcome {
        let Some((id, text)) = self.editing.take() else {
            return PanelOutcome::NONE;
        };
        if !keep || self.screen.set_text(&id, text.trim()).is_err() {
            return PanelOutcome::NONE;
        }
        self.apply_ordinary()
    }

    /// The player pressed `name` (or `None`: cancelled) while a row waited for a key. The key becomes the row's first one (the one it had before is kept as
    /// the second, the oldest is dropped) and is taken from every other key row, then it is applied.
    pub fn capture(&mut self, name: Option<&str>) -> PanelOutcome {
        let Some(id) = self.capturing.take() else {
            return PanelOutcome::NONE;
        };
        let Some(name) = name.map(str::trim).filter(|n| !n.is_empty()) else {
            return PanelOutcome::NONE;
        };
        let mut names = vec![name.to_owned()];
        for old in split_keys(self.screen.pending(&id).unwrap_or_default()) {
            if names.len() < KEYS_PER_ROW && !names.contains(&old) {
                names.push(old);
            }
        }
        let _ = self.screen.set_text(&id, &names.join(KEY_SEPARATOR));
        for other in self.key_rows() {
            if other != id {
                let kept: Vec<String> = split_keys(self.screen.pending(&other).unwrap_or_default())
                    .into_iter()
                    .filter(|n| n != name)
                    .collect();
                let _ = self.screen.set_text(&other, &kept.join(KEY_SEPARATOR));
            }
        }
        self.apply_ordinary()
    }

    /// Take the bindings of the focused row away, as Delete does while it waits for one; nothing on any other row or under
    /// a question.
    pub fn clear_focused(&mut self) -> PanelOutcome {
        let on_keys = self.slot == Slot::Row
            && self
                .screen
                .row(self.screen.focused())
                .is_some_and(|r| r.kind == RowKind::Key);
        let busy = self.asking.is_some()
            || self.editing.is_some()
            || self.capturing.is_some()
            || self.screen.is_confirming();
        if !on_keys || busy {
            return PanelOutcome::NONE;
        }
        self.capturing = Some(self.screen.focused().to_owned());
        self.capture_clear()
    }

    /// The row waiting for a key has all its keys taken away (Delete while capturing).
    pub fn capture_clear(&mut self) -> PanelOutcome {
        let Some(id) = self.capturing.take() else {
            return PanelOutcome::NONE;
        };
        let _ = self.screen.set_text(&id, "");
        self.apply_ordinary()
    }

    fn key_rows(&self) -> Vec<String> {
        (0..self.screen.tab_names().len())
            .flat_map(|t| self.screen.rows_in(t))
            .filter(|r| r.kind == RowKind::Key)
            .map(|r| r.id.clone())
            .collect()
    }

    /// Whether the focused row is one of keys or of text (Enter starts a capture or typing instead of a step).
    fn focused_is_key(&self) -> bool {
        self.screen
            .row(self.screen.focused())
            .is_some_and(|r| matches!(r.kind, RowKind::Key | RowKind::Text { .. }))
    }

    /// The first row of the tab that shows, and how many rows the tab has.
    pub(crate) fn scroll_window(&self) -> (usize, usize) {
        (self.scroll, self.rows_in_tab())
    }

    /// Whether a finger can drag the rows of the page: more rows than are in view, and nothing open over them.
    pub fn scrollable(&self) -> bool {
        !matches!(self.slot, Slot::Hub(_))
            && self.asking.is_none()
            && self.editing.is_none()
            && self.capturing.is_none()
            && !self.screen.is_confirming()
            && self.rows_in_tab() > self.visible()
    }

    /// Scroll by a finger dragging the rows (T03-106): they follow it, `canvas_dy` canvas units down when positive. The focus
    /// goes to a row still in view, so that the list does not jump back to it.
    pub fn pan(&mut self, canvas_dy: f32) {
        if !self.scrollable() || !canvas_dy.is_finite() {
            return;
        }
        let pitch = if self.original {
            finger::pitch(ORIGINAL_PITCH)
        } else {
            ROW_H + ROW_GAP
        };
        self.pan_rest -= canvas_dy / pitch;
        let rows = self.pan_rest.trunc();
        self.pan_rest -= rows;
        let most = self.rows_in_tab().saturating_sub(self.visible());
        self.scroll = (self.scroll as isize + rows as isize).clamp(0, most as isize) as usize;
        if self.slot == Slot::Row {
            let at = self
                .row_index()
                .clamp(self.scroll, self.scroll + self.visible() - 1);
            if let Some(id) = self
                .screen
                .rows_in(self.screen.tab())
                .get(at)
                .map(|r| r.id.clone())
            {
                self.screen.focus_row(&id);
            }
        }
    }

    /// Keep the focused row on the screen.
    fn follow_focus(&mut self) {
        let at = self.row_index();
        if at < self.scroll {
            self.scroll = at;
        } else if at >= self.scroll + self.visible() {
            self.scroll = at + 1 - self.visible();
        }
        self.scroll = self
            .scroll
            .min(self.rows_in_tab().saturating_sub(self.visible()));
    }

    /// The screen: its applied values are what the game uses.
    pub fn screen(&self) -> &SettingsScreen {
        &self.screen
    }

    /// [`SettingsScreen::set_hint`] on the panel's screen.
    pub fn set_hint(&mut self, id: &str, hint: &'static str) -> bool {
        self.screen.set_hint(id, hint)
    }

    /// [`SettingsScreen::default_to_preset`] on the panel's screen.
    pub fn default_to_preset(&mut self, id: &str, word: &str) {
        self.screen.default_to_preset(id, word);
    }

    /// [`SettingsScreen::set_choices`] on the panel's screen.
    pub fn set_choices(&mut self, id: &str, words: Vec<String>) -> bool {
        self.screen.set_choices(id, words)
    }

    /// Advance the clock to `now` seconds (any steady source, as the screen's own `apply` and `tick`): a countdown that ran out puts the old values back.
    /// Returns whether it did.
    pub fn tick(&mut self, now: f32) -> bool {
        if now.is_finite() {
            self.now = now;
        }
        let reverted = self.screen.tick(self.now).is_some();
        if reverted {
            self.go_on_after_confirm();
        }
        reverted
    }

    /// Whether the "keep these settings?" question is open.
    pub fn is_confirming(&self) -> bool {
        self.screen.is_confirming()
    }

    // ------------------------------------------------------------------ input

    /// Handle one input.
    pub fn handle(&mut self, input: UiInput) -> PanelOutcome {
        let mut outcome = self.handle_input(input);
        // A page opened straight (from the profile settings) has no page of links behind it: Back from it leaves the screen.
        if self.direct.is_some() && self.on_hub() {
            outcome.close = true;
        }
        self.follow_focus();
        outcome
    }

    fn handle_input(&mut self, input: UiInput) -> PanelOutcome {
        if self.asking.is_some() {
            return self.answer_question(input);
        }
        if self.editing.is_some() {
            // A click while typing ends it as Enter does; Back drops the text. The keys come through `edit_text` and the others.
            return match input {
                UiInput::Nav(NavInput::Back) => self.edit_finish(false),
                UiInput::PointerPressed(_) => self.edit_finish(true),
                _ => PanelOutcome::NONE,
            };
        }
        if self.capturing.is_some() {
            // A click or a direction while waiting for a key: the host's keys come through `capture`; this stops the wait.
            if matches!(
                input,
                UiInput::Nav(NavInput::Back) | UiInput::PointerPressed(_)
            ) {
                self.capturing = None;
            }
            return PanelOutcome::NONE;
        }
        match input {
            UiInput::Nav(n) => self.handle_nav(n),
            UiInput::PointerMoved(p) if self.dragging.is_some() => self.drag_to(p.x),
            UiInput::PointerMoved(p) => {
                if let Some(slot) = self.slot_at(p) {
                    self.slot = slot;
                }
                PanelOutcome::NONE
            }
            UiInput::PointerPressed(p) => self.click(p),
            UiInput::PointerReleased(_) => {
                self.dragging = None;
                PanelOutcome::NONE
            }
        }
    }

    fn handle_nav(&mut self, n: NavInput) -> PanelOutcome {
        if self.screen.is_confirming() {
            return match n {
                NavInput::Activate => {
                    self.screen.confirm();
                    self.go_on_after_confirm();
                    PanelOutcome::APPLIED
                }
                NavInput::Back => {
                    self.screen.revert_applied();
                    self.go_on_after_confirm();
                    PanelOutcome::APPLIED
                }
                _ => PanelOutcome::NONE,
            };
        }
        if self.hub.is_some() {
            return self.handle_hub_nav(n);
        }
        match (self.slot, n) {
            (_, NavInput::Back) => {
                self.screen.revert();
                PanelOutcome::CLOSE
            }
            (Slot::Tabs, NavInput::Left) => {
                self.screen.prev_tab();
                self.scroll = 0;
                PanelOutcome::NONE
            }
            (Slot::Tabs, NavInput::Right | NavInput::Activate) => {
                self.screen.next_tab();
                self.scroll = 0;
                PanelOutcome::NONE
            }
            (Slot::Tabs, NavInput::Down) => {
                self.focus_first_row();
                PanelOutcome::NONE
            }
            (Slot::Tabs, NavInput::Up) => {
                self.slot = Slot::Footer(0);
                PanelOutcome::NONE
            }
            (Slot::Row, NavInput::Up) => {
                if self.row_index() == 0 {
                    self.slot = Slot::Tabs;
                } else {
                    let _ = self.screen.press(NavInput::Up);
                }
                PanelOutcome::NONE
            }
            (Slot::Row, NavInput::Down) => {
                if self.row_index() + 1 >= self.rows_in_tab() {
                    self.slot = Slot::Footer(0);
                } else {
                    let _ = self.screen.press(NavInput::Down);
                }
                PanelOutcome::NONE
            }
            (Slot::Row, edit) => self.edit_row(edit),
            (Slot::Footer(i), NavInput::Left) => {
                self.slot = Slot::Footer(i.saturating_sub(1));
                PanelOutcome::NONE
            }
            (Slot::Footer(i), NavInput::Right) => {
                self.slot = Slot::Footer((i + 1).min(LABELS.len() - 1));
                PanelOutcome::NONE
            }
            (Slot::Footer(_), NavInput::Up) => {
                self.focus_last_row();
                PanelOutcome::NONE
            }
            (Slot::Footer(_), NavInput::Down) => {
                self.slot = Slot::Tabs;
                PanelOutcome::NONE
            }
            (Slot::Footer(i), NavInput::Activate) => self.press_footer(i),
            (Slot::Hub(_), _) => PanelOutcome::NONE,
        }
    }

    /// A left, right or activate on the focused row: edit it, then apply what is not risky.
    fn edit_row(&mut self, input: NavInput) -> PanelOutcome {
        if self.focused_is_key() {
            if input == NavInput::Activate {
                let id = self.screen.focused().to_owned();
                if let Some(RowKind::Text { .. }) = self.screen.row(&id).map(|r| &r.kind) {
                    let now = self.screen.pending(&id).unwrap_or_default().to_owned();
                    self.editing = Some((id, now));
                } else {
                    self.capturing = Some(id);
                }
            }
            return PanelOutcome::NONE;
        }
        match self.screen.press(input) {
            Ok(Nav::Changed) => self.apply_ordinary(),
            _ => PanelOutcome::NONE,
        }
    }

    /// Apply every pending change except those of risky rows, which stay pending for **Apply**.
    fn apply_ordinary(&mut self) -> PanelOutcome {
        let held: Vec<String> = self
            .screen
            .changed()
            .into_iter()
            .filter(|c| self.screen.is_risky(&c.id))
            .map(|c| c.id)
            .collect();
        let outcome = self.screen.apply_except(self.now, &held);
        PanelOutcome {
            applied: outcome.is_ok_and(|o| !o.changes.is_empty()),
            close: false,
            ..PanelOutcome::NONE
        }
    }

    fn press_footer(&mut self, i: usize) -> PanelOutcome {
        match i {
            0 => {
                self.ask(hub::Asking::Apply);
                PanelOutcome::NONE
            }
            1 => {
                self.ask(hub::Asking::Defaults);
                PanelOutcome::NONE
            }
            _ => {
                self.screen.revert();
                PanelOutcome::CLOSE
            }
        }
    }

    /// Apply what waits, as the Apply button does; the outcome says whether a value changed (a display change may open the countdown).
    pub(super) fn apply_pending(&mut self) -> PanelOutcome {
        PanelOutcome {
            applied: self
                .screen
                .apply(self.now)
                .is_ok_and(|o| !o.changes.is_empty()),
            close: false,
            ..PanelOutcome::NONE
        }
    }

    /// Every row of every tab at its default and applied: the Defaults button of the layout without a hub.
    pub(super) fn defaults_all(&mut self) -> PanelOutcome {
        if self.screen.reset_all().is_err() {
            return PanelOutcome::NONE;
        }
        self.apply_pending()
    }

    fn click(&mut self, p: Vec2) -> PanelOutcome {
        if self.screen.is_confirming() {
            // Only its two buttons answer it: a click elsewhere must not keep a picture the player cannot see.
            let [keep, revert] = self.confirm_rects();
            return if keep.contains(p) {
                self.handle_nav(NavInput::Activate)
            } else if revert.contains(p) {
                self.handle_nav(NavInput::Back)
            } else {
                PanelOutcome::NONE
            };
        }
        if self.hub.is_some() && self.original && Self::back_rect().contains(p) {
            return self.hub_back();
        }
        let Some(slot) = self.slot_at(p) else {
            return PanelOutcome::NONE;
        };
        self.slot = slot;
        match slot {
            Slot::Tabs => {
                if let Some(tab) =
                    (0..self.screen.tab_names().len()).find(|&t| self.tab_rect(t).contains(p))
                {
                    self.screen.select_tab(tab);
                    self.scroll = 0;
                }
                PanelOutcome::NONE
            }
            Slot::Row => self.click_row(p),
            Slot::Footer(i) if self.hub.is_some() => self.press_hub_footer(i),
            Slot::Footer(i) => self.press_footer(i),
            Slot::Hub(i) => self.open_hub_entry(i),
        }
    }

    /// A click on the focused row. On a slider's track it sets the value where the pointer is and starts a drag (the moves that follow keep setting it, the
    /// release ends it). Elsewhere: a step down on the left arrow, up on the right one, else a flip (a key row waits for a key). The places are those the
    /// skin draws: the original's look puts the track, the arrows and the value at fixed shares of the row's width.
    fn click_row(&mut self, p: Vec2) -> PanelOutcome {
        let rect = self.row_rect(self.row_index().saturating_sub(self.scroll));
        if !self.focused_is_key() {
            let track = self.track_rect(rect);
            let slider = self
                .screen
                .row(self.screen.focused())
                .is_some_and(|r| Self::slider_of(&r.kind).is_some());
            // A little beyond the ends, so that a finger can set the lowest and highest values.
            if slider && p.x >= track.x - 24.0 && p.x <= track.x + track.w + 24.0 {
                self.dragging = Some(self.screen.focused().to_owned());
                return self.drag_to(p.x);
            }
        }
        let dx = p.x - rect.x;
        let (down_from, up_from) = if self.original {
            // After the track (a fifth of the row, from 42 %): the left arrow's share, then the value's, then the right arrow's.
            (rect.w * 0.62, rect.w * 0.87)
        } else {
            (CLICK_DOWN_FROM, CLICK_UP_FROM)
        };
        // T03-146: a stray tap of a thumb must not raise a volume: with a finger a tap on the caption (or the value) of a slider
        // only selects the row, and the track and the arrows change it. A choice or a switch still flips at a tap.
        let slider = self
            .screen
            .row(self.screen.focused())
            .is_some_and(|r| Self::slider_of(&r.kind).is_some());
        let input = if dx < down_from || self.focused_is_key() {
            NavInput::Activate
        } else if self.original && dx < rect.w * 0.735 {
            NavInput::Left
        } else if self.original && dx < up_from {
            NavInput::Activate
        } else if self.original || dx >= up_from {
            NavInput::Right
        } else {
            NavInput::Left
        };
        if input == NavInput::Activate && slider && finger::on() {
            return PanelOutcome::NONE;
        }
        self.edit_row(input)
    }

    /// Where the slider's track is within the row at `rect`.
    fn track_rect(&self, rect: Rect) -> Rect {
        if self.original {
            Rect {
                x: rect.x + rect.w * 0.42,
                w: rect.w * 0.2,
                ..rect
            }
        } else {
            Rect {
                x: rect.x + TRACK_X,
                w: TRACK_W,
                ..rect
            }
        }
    }

    /// The smallest, largest and step of a kind of row that has a track.
    fn slider_of(kind: &RowKind) -> Option<(f32, f32, f32)> {
        match kind {
            RowKind::Range { min, max, step } => Some((*min, *max, *step)),
            RowKind::Count { min, max, step } => Some((*min as f32, *max as f32, *step as f32)),
            _ => None,
        }
    }

    /// The pointer at window x `x` while dragging: the dragged slider takes the value of that place on its track, on the row's grid.
    fn drag_to(&mut self, x: f32) -> PanelOutcome {
        let Some(id) = self.dragging.clone() else {
            return PanelOutcome::NONE;
        };
        let Some((min, max, step)) = self.screen.row(&id).and_then(|r| Self::slider_of(&r.kind))
        else {
            return PanelOutcome::NONE;
        };
        let Some(at) = self
            .screen
            .rows_in(self.screen.tab())
            .iter()
            .position(|r| r.id == id)
            .and_then(|i| i.checked_sub(self.scroll))
        else {
            return PanelOutcome::NONE;
        };
        let track = self.track_rect(self.row_rect(at));
        let share = ((x - track.x) / track.w).clamp(0.0, 1.0);
        let steps = ((share * (max - min)) / step.max(f32::EPSILON)).round();
        let value = (min + steps * step).clamp(min, max);
        // Four decimals, as the model's own steps are, with no trailing zeros ("0.5", not "0.5000").
        let text = format!("{value:.4}");
        let text = text.trim_end_matches('0').trim_end_matches('.');
        let before = self.screen.pending(&id).map(str::to_owned);
        if self.screen.set_text(&id, text).is_err() || self.screen.pending(&id) == before.as_deref()
        {
            return PanelOutcome::NONE;
        }
        self.apply_ordinary()
    }

    // ------------------------------------------------------------------ focus

    fn rows_in_tab(&self) -> usize {
        self.screen.rows_in(self.screen.tab()).len()
    }

    /// The position of the focused row within its tab.
    fn row_index(&self) -> usize {
        let focused = self.screen.focused();
        self.screen
            .rows_in(self.screen.tab())
            .iter()
            .position(|r| r.id == focused)
            .unwrap_or(0)
    }

    fn focus_first_row(&mut self) {
        if let Some(id) = self
            .screen
            .rows_in(self.screen.tab())
            .first()
            .map(|r| r.id.clone())
        {
            self.screen.focus_row(&id);
        }
        self.slot = Slot::Row;
    }

    fn focus_last_row(&mut self) {
        if let Some(id) = self
            .screen
            .rows_in(self.screen.tab())
            .last()
            .map(|r| r.id.clone())
        {
            self.screen.focus_row(&id);
        }
        self.slot = Slot::Row;
    }

    /// What lies under `p`; moves the screen's row focus to the row found.
    fn slot_at(&mut self, p: Vec2) -> Option<Slot> {
        if self.screen.is_confirming() {
            return None;
        }
        if let Some(hub) = &self.hub {
            if matches!(self.slot, Slot::Hub(_)) {
                return (0..hub.entries.len())
                    .find(|&i| Self::hub_rect(i, hub.entries.len()).contains(p))
                    .map(Slot::Hub);
            }
        } else if (0..self.screen.tab_names().len()).any(|t| self.tab_rect(t).contains(p)) {
            return Some(Slot::Tabs);
        }
        let ids: Vec<String> = self
            .screen
            .rows_in(self.screen.tab())
            .iter()
            .skip(self.scroll)
            .take(self.visible())
            .map(|r| r.id.clone())
            .collect();
        for (i, id) in ids.iter().enumerate() {
            if self.row_rect(i).contains(p) {
                self.screen.focus_row(id);
                return Some(Slot::Row);
            }
        }
        (0..self.footer_count())
            .find(|&i| self.footer_rect(i).contains(p))
            .map(Slot::Footer)
    }

    // ------------------------------------------------------------------ layout

    pub(crate) fn tab_rect(&self, tab: usize) -> Rect {
        let n = self.screen.tab_names().len() as f32;
        if self.original {
            // The tabs share the width of the rows, side by side.
            let w = ORIGINAL_ROW_W / n;
            return finger::taller_toward(
                Rect {
                    x: (CANVAS_W - ORIGINAL_ROW_W) / 2.0 + tab as f32 * w,
                    y: 98.0 * SY,
                    w,
                    h: 22.0 * SY,
                },
                -1.0,
            );
        }
        let total = n * TAB_W + (n - 1.0) * TAB_GAP;
        Rect {
            x: (CANVAS_W - total) / 2.0 + tab as f32 * (TAB_W + TAB_GAP),
            y: TABS_Y,
            w: TAB_W,
            h: TABS_H,
        }
    }

    pub(crate) fn row_rect(&self, row: usize) -> Rect {
        if self.original {
            let pitch = finger::pitch(ORIGINAL_PITCH);
            return Rect {
                x: (CANVAS_W - ORIGINAL_ROW_W) / 2.0,
                y: ORIGINAL_ROWS_TOP + row as f32 * pitch,
                w: ORIGINAL_ROW_W,
                h: finger::row_height(ORIGINAL_PITCH, 20.0 * SY),
            };
        }
        Rect {
            x: (CANVAS_W - ROW_W) / 2.0,
            y: ROWS_Y + row as f32 * (ROW_H + ROW_GAP),
            w: ROW_W,
            h: ROW_H,
        }
    }

    /// The YES and NO buttons of the "keep these settings?" countdown.
    fn confirm_rects(&self) -> [Rect; 2] {
        let original = self.original;
        [0.0, 1.0].map(|i: f32| {
            if original {
                finger::taller(Rect {
                    x: (215.0 + 120.0 * i) * SX,
                    y: 262.0 * SY,
                    w: 90.0 * SX,
                    h: 24.0 * SY,
                })
            } else {
                Rect {
                    x: CANVAS_W / 2.0 - 260.0 + 300.0 * i,
                    y: 560.0,
                    w: 220.0,
                    h: 60.0,
                }
            }
        })
    }

    // ------------------------------------------------------------------ drawing

    /// Replace the contents of `list` with this screen, back to front. Unlike the other menu screens this builds some owned text (the values), so it
    /// allocates a little per frame.
    pub fn draw_into(&self, list: &mut DrawList) {
        list.clear();
        list.texts.push(TextRun {
            pos: Vec2 {
                x: CANVAS_W / 2.0,
                y: TITLE_Y,
            },
            // The placeholder's title is in the case of the old tabbed screen; a page keeps its title as it is given.
            text: match self.caption() {
                caption if caption == "OPTIONS" => "Options".into(),
                caption => caption.into(),
            },
            size: 80.0,
            color: theme::TEXT,
            align: TextAlign::Center,
            wrap: None,
            spans: Vec::new(),
        });
        if matches!(self.slot, Slot::Hub(_)) {
            self.draw_hub_entries(list);
            return;
        }
        if self.hub.is_none() {
            self.draw_tabs(list);
        }
        self.draw_rows(list);
        self.draw_scroll_marks(list);
        self.draw_footer(list);
        if self.screen.is_confirming() {
            self.draw_confirm(list);
        }
        if let Some(question) = self.question() {
            Self::draw_question(&question, list);
        }
    }

    fn label(
        list: &mut DrawList,
        r: Rect,
        x: f32,
        text: impl Into<Cow<'static, str>>,
        align: TextAlign,
    ) {
        list.texts.push(TextRun {
            pos: Vec2 {
                x,
                y: r.y + TEXT_TOP,
            },
            text: text.into(),
            size: TEXT_SIZE,
            color: theme::TEXT,
            align,
            wrap: None,
            spans: Vec::new(),
        });
    }

    pub(crate) fn footer_rect(&self, i: usize) -> Rect {
        let n = self.footer_count() as f32;
        if self.original {
            let (w, gap) = if self.hub.is_some() {
                (170.0 * SX, 8.0 * SX)
            } else {
                (96.0 * SX, 12.0 * SX)
            };
            // Four buttons (the Video page with Auto detect) do not fit at the usual width: they share what the screen has.
            let w = w.min((CANVAS_W - 16.0 * SX - (n - 1.0) * gap) / n);
            let total = n * w + (n - 1.0) * gap;
            let rect = Rect {
                x: (CANVAS_W - total) / 2.0 + i as f32 * (w + gap),
                y: 362.0 * SY,
                w,
                h: 22.0 * SY,
            };
            return match finger::press() {
                Some(press) if press > rect.h => Rect {
                    y: self.touch_footer_top(),
                    h: press,
                    ..rect
                },
                _ => rect,
            };
        }
        let total = n * FOOTER_W + (n - 1.0) * FOOTER_GAP;
        Rect {
            x: (CANVAS_W - total) / 2.0 + i as f32 * (FOOTER_W + FOOTER_GAP),
            y: FOOTER_Y,
            w: FOOTER_W,
            h: FOOTER_H,
        }
    }

    fn draw_tabs(&self, list: &mut DrawList) {
        for (t, name) in self.screen.tab_names().iter().enumerate() {
            let r = self.tab_rect(t);
            let current = t == self.screen.tab();
            let color = match (current, self.slot == Slot::Tabs) {
                (true, true) => theme::FOCUSED,
                (true, false) => theme::SELECTED,
                _ => theme::IDLE,
            };
            list.quads.push(Quad { rect: r, color });
            // Only a risky row can still be pending: every other edit is applied as it is made.
            let text = if self.screen.changed_in_tab(t) > 0 {
                Cow::Owned(format!("{name} *"))
            } else {
                Cow::Owned((*name).to_owned())
            };
            Self::label(list, r, r.x + r.w / 2.0, text, TextAlign::Center);
        }
    }

    fn draw_rows(&self, list: &mut DrawList) {
        let view = self.screen.view(self.screen.tab());
        let shown = view.iter().skip(self.scroll).take(self.visible());
        for (i, row) in shown.enumerate() {
            let r = self.row_rect(i);
            let focused = self.slot == Slot::Row && row.focused;
            list.quads.push(Quad {
                rect: r,
                color: if focused { theme::FOCUSED } else { theme::IDLE },
            });
            Self::label(list, r, r.x + LABEL_X, row.label.clone(), TextAlign::Left);
            if let Some(fraction) = self.fraction(row) {
                let track = Rect {
                    x: r.x + TRACK_X,
                    y: r.y + ROW_H / 2.0 - 4.0,
                    w: TRACK_W,
                    h: 8.0,
                };
                list.quads.push(Quad {
                    rect: track,
                    color: theme::TRACK,
                });
                list.quads.push(Quad {
                    rect: Rect {
                        w: track.w * fraction,
                        ..track
                    },
                    color: theme::TRACK_FILL,
                });
            }
            if row.can_decrease {
                Self::label(list, r, r.x + LEFT_ARROW_X, "<", TextAlign::Center);
            }
            if row.can_increase {
                Self::label(list, r, r.x + RIGHT_ARROW_X, ">", TextAlign::Center);
            }
            let waiting = self.capturing.as_deref() == Some(row.id.as_str());
            let value =
                if let Some((_, typed)) = self.editing.as_ref().filter(|(id, _)| *id == row.id) {
                    format!("{typed}_")
                } else if waiting {
                    press_text(&row.id).to_owned()
                } else if row.changed {
                    format!("{} *", row.value)
                } else {
                    row.value.clone()
                };
            list.texts.push(TextRun {
                pos: Vec2 {
                    x: r.x + VALUE_X,
                    y: r.y + TEXT_TOP,
                },
                text: Cow::Owned(value),
                size: TEXT_SIZE,
                color: if row.changed {
                    theme::PENDING
                } else {
                    theme::TEXT
                },
                align: TextAlign::Center,
                wrap: None,
                spans: Vec::new(),
            });
        }
    }

    /// The marks that say a long tab has rows above or below the ones shown.
    fn draw_scroll_marks(&self, list: &mut DrawList) {
        let (first, total) = self.scroll_window();
        let x = (CANVAS_W + ROW_W) / 2.0 + 30.0;
        if first > 0 {
            list.texts.push(TextRun {
                pos: Vec2 { x, y: ROWS_Y },
                text: "^".into(),
                size: TEXT_SIZE,
                color: theme::TEXT,
                align: TextAlign::Center,
                wrap: None,
                spans: Vec::new(),
            });
        }
        if first + self.visible() < total {
            list.texts.push(TextRun {
                pos: Vec2 {
                    x,
                    y: ROWS_Y + (self.visible() - 1) as f32 * (ROW_H + ROW_GAP),
                },
                text: "v".into(),
                size: TEXT_SIZE,
                color: theme::TEXT,
                align: TextAlign::Center,
                wrap: None,
                spans: Vec::new(),
            });
        }
    }

    /// How far along its range a range or count row is, 0 to 1, for the track.
    fn fraction(&self, row: &RowView) -> Option<f32> {
        let spec = self.screen.row(&row.id)?;
        let text = self.screen.pending(&row.id)?;
        let (min, max, v) = match &spec.kind {
            RowKind::Range { min, max, .. } => (*min, *max, text.parse::<f32>().ok()?),
            RowKind::Count { min, max, .. } => {
                (*min as f32, *max as f32, text.parse::<f32>().ok()?)
            }
            _ => return None,
        };
        (max > min).then(|| ((v - min) / (max - min)).clamp(0.0, 1.0))
    }

    fn draw_footer(&self, list: &mut DrawList) {
        for i in 0..self.footer_count() {
            let r = self.footer_rect(i);
            let focused = self.slot == Slot::Footer(i);
            list.quads.push(Quad {
                rect: r,
                color: if focused { theme::FOCUSED } else { theme::IDLE },
            });
            let text = Cow::Owned(self.footer_label(i));
            Self::label(list, r, r.x + r.w / 2.0, text, TextAlign::Center);
        }
        let hint = self.hint();
        list.texts.push(TextRun {
            pos: Vec2 {
                x: CANVAS_W / 2.0,
                y: CANVAS_H - 70.0,
            },
            text: hint.into(),
            size: 26.0,
            color: theme::TEXT,
            align: TextAlign::Center,
            wrap: None,
            spans: Vec::new(),
        });
    }

    /// The line under the buttons: what the focused part does.
    fn hint(&self) -> &'static str {
        if self.editing.is_some() {
            "Type the text. Enter keeps it, Esc leaves it as it was."
        } else if self
            .capturing
            .as_deref()
            .is_some_and(|id| id.starts_with(PAD_ROW_PREFIX))
        {
            "Press the pad button to use. Start or Esc keeps the old one, Delete takes it away."
        } else if self.capturing.is_some() {
            "Press the key or mouse button to use. Delete takes the keys away, Esc keeps them."
        } else if self.slot == Slot::Row
            && let Some(hint) = self
                .screen
                .row(self.screen.focused())
                .map(|r| r.hint)
                .filter(|h| !h.is_empty())
        {
            hint
        } else if self
            .screen
            .row(self.screen.focused())
            .is_some_and(|r| matches!(r.kind, RowKind::Text { .. }))
        {
            "Enter then type; Enter keeps the text."
        } else if self.slot == Slot::Row && self.screen.focused().starts_with(PAD_ROW_PREFIX) {
            "Enter, then a pad button rebinds it: the new one goes first, the one before stays second, and no other action keeps it."
        } else if self.focused_is_key() {
            "Enter then a key rebinds it: the new key goes first, the one before stays second, and no other action keeps it."
        } else if self.screen.has_changes() {
            "* Marked values wait for Apply; the display mode and the resolution ask before they stay."
        } else if self.screen.tab_names().get(self.screen.tab()) == Some(&"Video")
            // A phone has no window to choose (T03-112), so nothing waits there.
            && self.screen.rows_in(self.screen.tab()).iter().any(|r| r.risky)
        {
            "Left and right change a value. Most take effect at once; the display mode and the resolution wait for Apply; anti-aliasing applies on the next level load."
        } else if self.slot == Slot::Row
            && self
                .screen
                .row(self.screen.focused())
                .is_some_and(|r| Self::slider_of(&r.kind).is_some())
        {
            "Left and right move the slider; a press or a drag along its bar sets it. It takes effect at once."
        } else {
            "Left and right change a value; it takes effect at once."
        }
    }

    /// What there is to draw, with the positions of the screen's layout (the original's when [`OptionsPanel::set_original`] was called): for a host that
    /// draws the screen in its own look (`MenuSkin::draw`) instead of [`OptionsPanel::draw_into`].
    pub fn view(&self) -> OptionsView {
        if let Slot::Hub(focus) = self.slot {
            return OptionsView {
                caption: self.caption(),
                entries: self.hub_view(focus),
                back: self.original.then(Self::back_rect),
                ..OptionsView::default()
            };
        }
        let tabs = self
            .screen
            .tab_names()
            .iter()
            .enumerate()
            .filter(|_| self.hub.is_none())
            .map(|(t, name)| ViewTab {
                rect: self.tab_rect(t),
                name: if self.screen.changed_in_tab(t) > 0 {
                    format!("{name} *")
                } else {
                    (*name).to_owned()
                },
                current: t == self.screen.tab(),
                focused: self.slot == Slot::Tabs && t == self.screen.tab(),
            })
            .collect();
        let rows = self
            .screen
            .view(self.screen.tab())
            .iter()
            .skip(self.scroll)
            .take(self.visible())
            .enumerate()
            .map(|(i, row)| ViewRow {
                rect: self.row_rect(i),
                label: row.label.clone(),
                value: if let Some((_, typed)) =
                    self.editing.as_ref().filter(|(id, _)| *id == row.id)
                {
                    format!("{typed}_")
                } else if self.capturing.as_deref() == Some(row.id.as_str()) {
                    press_text(&row.id).to_owned()
                } else if row.changed {
                    format!("{} *", row.value)
                } else {
                    row.value.clone()
                },
                focused: self.slot == Slot::Row && row.focused,
                changed: row.changed,
                waiting: self.capturing.as_deref() == Some(row.id.as_str())
                    || self.editing.as_ref().is_some_and(|(id, _)| *id == row.id),
                fraction: self.fraction(row),
                key: self
                    .screen
                    .row(&row.id)
                    .is_some_and(|r| r.kind == RowKind::Key),
                can_decrease: row.can_decrease,
                can_increase: row.can_increase,
            })
            .collect();
        let buttons = (0..self.footer_count())
            .map(|i| ViewButton {
                rect: self.footer_rect(i),
                label: self.footer_label(i),
                focused: self.slot == Slot::Footer(i),
            })
            .collect();
        let (first, total) = self.scroll_window();
        OptionsView {
            caption: self.caption(),
            entries: Vec::new(),
            back: (self.hub.is_some() && self.original).then(Self::back_rect),
            tabs,
            rows,
            buttons,
            hint: self.hint(),
            more_above: first > 0,
            more_below: first + self.visible() < total,
            question: self.question(),
            confirm_buttons: self.confirm_rects(),
            confirm: self.screen.is_confirming().then(|| {
                self.screen
                    .confirm_prompt(self.now)
                    .unwrap_or_else(|| "Keep these settings?".to_owned())
            }),
        }
    }

    /// Whether a slider is being dragged: a setting that moves the page itself waits for the release (T10-057).
    pub fn is_dragging(&self) -> bool {
        self.dragging.is_some()
    }

    fn draw_confirm(&self, list: &mut DrawList) {
        list.quads.push(Quad {
            rect: crate::geometry::COVER,
            color: theme::SHADE,
        });
        let panel = Rect {
            x: (CANVAS_W - 1000.0) / 2.0,
            y: 400.0,
            w: 1000.0,
            h: 240.0,
        };
        list.quads.push(Quad {
            rect: panel,
            color: theme::IDLE,
        });
        let prompt = self
            .screen
            .confirm_prompt(self.now)
            .unwrap_or_else(|| "Keep these settings?".to_owned());
        list.texts.push(TextRun {
            pos: Vec2 {
                x: CANVAS_W / 2.0,
                y: panel.y + 50.0,
            },
            text: Cow::Owned(prompt),
            size: 44.0,
            color: theme::TEXT,
            align: TextAlign::Center,
            wrap: None,
            spans: Vec::new(),
        });
        list.texts.push(TextRun {
            pos: Vec2 {
                x: CANVAS_W / 2.0,
                y: panel.y + 110.0,
            },
            text: "Enter keeps them, Esc goes back to the old ones.".into(),
            size: 32.0,
            color: theme::TEXT,
            align: TextAlign::Center,
            wrap: None,
            spans: Vec::new(),
        });
        for (rect, label) in self.confirm_rects().into_iter().zip(["YES", "NO"]) {
            list.quads.push(Quad {
                rect,
                color: theme::SHADE,
            });
            list.texts.push(TextRun {
                pos: Vec2 {
                    x: rect.x + rect.w / 2.0,
                    y: rect.y + 12.0,
                },
                text: label.into(),
                size: 36.0,
                color: theme::TEXT,
                align: TextAlign::Center,
                wrap: None,
                spans: Vec::new(),
            });
        }
    }
}

/// A tab of an [`OptionsView`].
#[derive(Clone, Debug, PartialEq)]
pub struct ViewTab {
    /// Where it is, in canvas units.
    pub rect: Rect,
    /// Its name, with a star when it has edits that wait for Apply.
    pub name: String,
    /// Whether it is the open tab.
    pub current: bool,
    /// Whether the focus is on the strip (and this is the open tab).
    pub focused: bool,
}

/// A row of an [`OptionsView`].
#[derive(Clone, Debug, PartialEq)]
pub struct ViewRow {
    /// Where it is, in canvas units.
    pub rect: Rect,
    /// What it is called.
    pub label: String,
    /// Its value as shown (a star when it waits for Apply, "Press a key..." while it waits for a key).
    pub value: String,
    /// Whether it has the focus.
    pub focused: bool,
    /// Whether the value waits for Apply.
    pub changed: bool,
    /// Whether it waits for a key to bind.
    pub waiting: bool,
    /// How far along its range a slider is, 0 to 1.
    pub fraction: Option<f32>,
    /// Whether the value is a key or a button, which the original writes in a box.
    pub key: bool,
    /// Whether a step down changes the value.
    pub can_decrease: bool,
    /// Whether a step up changes the value.
    pub can_increase: bool,
}

/// A button of an [`OptionsView`].
#[derive(Clone, Debug, PartialEq)]
pub struct ViewButton {
    /// Where it is, in canvas units.
    pub rect: Rect,
    /// What it says.
    pub label: String,
    /// Whether it has the focus.
    pub focused: bool,
}

/// What the options screen shows, without a look: see [`OptionsPanel::view`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OptionsView {
    /// The caption of the screen: `OPTIONS` for the hub or the strip of tabs, the page's title on a page.
    pub caption: String,
    /// The links of the hub's own screen (the rows and buttons are then empty), top to bottom.
    pub entries: Vec<ViewButton>,
    /// Where the "back" of the button bar is, for the screens that have a hub (the pointer can click it).
    pub back: Option<Rect>,
    /// The tab strip.
    pub tabs: Vec<ViewTab>,
    /// The rows that show.
    pub rows: Vec<ViewRow>,
    /// Apply, Defaults and Back.
    pub buttons: Vec<ViewButton>,
    /// The line of help.
    pub hint: &'static str,
    /// Whether there are rows above the ones shown.
    pub more_above: bool,
    /// Whether there are rows below the ones shown.
    pub more_below: bool,
    /// The question of the open "keep these settings?" countdown.
    pub confirm: Option<String>,
    /// Where the YES and NO of that countdown are; they answer only while it is open.
    pub confirm_buttons: [Rect; 2],
    /// The yes/no question over a page left with edits that wait for Apply (T10-092).
    pub question: Option<QuestionView>,
}

/// The key names of a row's value (`RowKind::Key`), in order.
pub fn split_keys(text: &str) -> Vec<String> {
    text.split(KEY_SEPARATOR)
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .collect()
}

#[path = "options_panel_hub.rs"]
mod hub;

#[cfg(test)]
#[path = "options_panel_tests.rs"]
mod tests;
