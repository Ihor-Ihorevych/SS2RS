//! The hub of the options screen (T10-092): the page of links, the pages that open from it, and Back returning to what opened them. Part of
//! [`OptionsPanel`](super::OptionsPanel); the settings and their edits are the panel's, as with the strip of tabs.
//!
//! The positions are those of the original's `cmsoptionsselection` layout (640 by 480 units): the four links stand in the middle at 200, 224, 249 and 274, and
//! the "back" of its button bar is the Esc key's entry at the lower left.

use super::{
    Answer, Asked, OptionsHub, OptionsPanel, PanelOutcome, Quad, QuestionView, Rect, SX, SY, Slot,
    TextAlign, TextRun, Vec2, ViewButton, theme,
};
use crate::finger::Stack;
use crate::menu::UiInput;
use crate::question::Question;
use ss2_core::input::NavInput;

/// What follows the answer to the question over a page with edits waiting for Apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Then {
    /// Back to what opened the page.
    Leave,
    /// Open the page `.0` that links from this one.
    Open(usize),
}

/// The question that is open over the options screen, and what its answer does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Asking {
    /// A page left (or another opened from it) with edits waiting for Apply: Yes applies them, No drops them, and the page is left either way.
    Leave(Then),
    /// The Apply button: Yes applies what waits, No drops it; the page stays.
    Apply,
    /// The Defaults button: Yes puts the rows at their defaults and applies them, No does nothing.
    Defaults,
}

/// What a button under the rows of a page does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    /// Open the page `.0` (the original's "Advanced Video Options" button).
    Link(usize),
    /// Choose the value the host's detection suggested for the page's quality row and apply it (the original's "Auto-Detect Quality" button).
    AutoDetect,
    /// The button the host gave the page ([`OptionsPanel::with_host_button`]).
    Host,
    /// Put the rows of this page at their defaults and apply them.
    Defaults,
    /// Apply what waits (the display mode and the resolution, which ask before they stay).
    Apply,
    /// Back to what opened this page (a button only where the screen has no button bar to click).
    Back,
}

/// The tops of the hub's links in the original's layout.
const HUB_TOPS: [f32; 4] = [200.0, 224.0, 249.0, 274.0];
/// Their spacing beyond the four of the layout, and their width and height.
const HUB_STEP: f32 = 25.0;
const HUB_W: f32 = 320.0;
const HUB_H: f32 = 25.0;

impl OptionsPanel {
    /// Show the options as the original does: a hub of links first (`hub.entries`), each opening a page of the rows of one tab, Back returning to what opened it,
    /// instead of one screen with a strip of tabs. The focus starts on the first link.
    #[must_use]
    pub fn with_hub(mut self, hub: OptionsHub) -> Self {
        self.hub = Some(hub);
        self.page = 0;
        self.slot = Slot::Hub(0);
        self.scroll = 0;
        self
    }

    /// Give the page that has the row `row` the original's **Auto-Detect Quality** button. Pressing it asks the host to test the machine
    /// ([`PanelOutcome::auto_detect`]); the host answers with [`OptionsPanel::apply_auto_detect`]. Without a hub, or with a `row` no page has, there
    /// is no button.
    #[must_use]
    pub fn with_auto_detect(mut self, row: &str) -> Self {
        self.auto_detect = Some(row.to_owned());
        self
    }

    /// Give the page that has the row `row` a button `label` whose work is the host's: pressing it says so
    /// ([`PanelOutcome::host_button`]) and changes nothing here. Without a hub, or with a `row` no page has, there is no button.
    #[must_use]
    pub fn with_host_button(mut self, row: &str, label: &str) -> Self {
        self.host_button = Some((row.to_owned(), label.to_owned()));
        self
    }

    /// Set the auto-detect row to `value`, what the host's test chose, and apply it at once, as the original selects the preset its performance test
    /// returns and runs it.
    pub fn apply_auto_detect(&mut self, value: &str) -> PanelOutcome {
        if let Some(row) = self.auto_detect.clone()
            && self.screen.set_text(&row, value).is_ok()
        {
            return self.apply_ordinary();
        }
        PanelOutcome::NONE
    }

    /// Open the page captioned `title` as the first screen, with the focus on the row `row` (the page's first when `None`), the way the original's profile
    /// settings link to its controls and its game options: Back from the page leaves the options screen instead of showing the page of links. `false`, and
    /// nothing changes, when the panel has no hub or no such page.
    pub fn open_direct(&mut self, title: &str, row: Option<&str>) -> bool {
        let Some(page) = self
            .hub
            .as_ref()
            .and_then(|h| h.pages.iter().position(|p| p.title == title))
        else {
            return false;
        };
        self.open_page(page);
        if let Some(row) = row {
            self.screen.focus_row(row);
        }
        self.direct = Some(page);
        true
    }

    /// The hub of pages, if the panel has one.
    pub fn hub(&self) -> Option<&OptionsHub> {
        self.hub.as_ref()
    }

    /// Whether the panel shows the hub's own page of links.
    pub fn on_hub(&self) -> bool {
        matches!(self.slot, Slot::Hub(_))
    }

    /// The caption of the screen: the page's title, `OPTIONS` on the hub (and with the strip of tabs).
    pub(super) fn caption(&self) -> String {
        match (&self.hub, self.slot) {
            (Some(hub), slot) if !matches!(slot, Slot::Hub(_)) => hub
                .pages
                .get(self.page)
                .map_or_else(|| "OPTIONS".to_owned(), |p| p.title.clone()),
            _ => "OPTIONS".to_owned(),
        }
    }

    /// Where a link of the hub is, in canvas units.
    pub(super) fn hub_rect(i: usize, count: usize) -> Rect {
        let top = HUB_TOPS.get(i).copied().unwrap_or_else(|| {
            HUB_TOPS[HUB_TOPS.len() - 1] + HUB_STEP * (i + 1 - HUB_TOPS.len()) as f32
        });
        let rect = Rect {
            x: (320.0 - HUB_W / 2.0) * SX,
            y: (top - 16.0) * SY,
            w: HUB_W * SX,
            h: HUB_H * SY,
        };
        // With a finger the links are as tall as it needs, in a stack that stands where the room is (T03-106).
        let first = (HUB_TOPS[0] - 16.0) * SY;
        match Stack::for_finger(count, first, HUB_STEP * SY, 222.0, 822.0, 1) {
            Some(stack) => Rect {
                y: stack.top + i as f32 * stack.pitch,
                h: stack.pitch,
                ..rect
            },
            None => rect,
        }
    }

    /// The "back" of the original's button bar (the Esc key and its word), which the pointer can click.
    pub(super) fn back_rect() -> Rect {
        crate::finger::taller(Rect {
            x: 48.5 * SX,
            y: 408.5 * SY,
            w: 90.0 * SX,
            h: 32.0 * SY,
        })
    }

    /// The links of the hub's page, for [`OptionsPanel::view`].
    pub(super) fn hub_view(&self, focus: usize) -> Vec<ViewButton> {
        let Some(hub) = &self.hub else {
            return Vec::new();
        };
        hub.entries
            .iter()
            .enumerate()
            .map(|(i, &page)| ViewButton {
                rect: Self::hub_rect(i, hub.entries.len()),
                label: hub.pages[page].title.clone(),
                focused: i == focus,
            })
            .collect()
    }

    /// The links of the hub's page in the placeholder look.
    pub(super) fn draw_hub_entries(&self, list: &mut crate::draw::DrawList) {
        let Slot::Hub(focus) = self.slot else {
            return;
        };
        for view in self.hub_view(focus) {
            list.quads.push(Quad {
                rect: view.rect,
                color: if view.focused {
                    theme::FOCUSED
                } else {
                    theme::IDLE
                },
            });
            list.texts.push(TextRun {
                pos: Vec2 {
                    x: view.rect.x + view.rect.w / 2.0,
                    y: view.rect.y + 9.0,
                },
                text: view.label.into(),
                size: 32.0,
                color: theme::TEXT,
                align: TextAlign::Center,
                wrap: None,
                spans: Vec::new(),
            });
        }
    }

    // ------------------------------------------------------------------ buttons

    /// The buttons under the rows of the current page, left to right: the pages that open from it, Defaults, Apply where a row waits for it, and Back where the
    /// screen has no button bar. Without a hub: Apply, Defaults and Back.
    fn actions(&self) -> Vec<Action> {
        let Some(page) = self.hub.as_ref().and_then(|h| h.pages.get(self.page)) else {
            return Vec::new();
        };
        let mut out: Vec<Action> = page.links.iter().map(|&p| Action::Link(p)).collect();
        if let Some(row) = &self.auto_detect
            && self.screen.rows_in(page.tab).iter().any(|r| r.id == *row)
        {
            out.push(Action::AutoDetect);
        }
        if let Some((row, _)) = &self.host_button
            && self.screen.rows_in(page.tab).iter().any(|r| r.id == *row)
        {
            out.push(Action::Host);
        }
        out.push(Action::Defaults);
        if self.screen.rows_in(page.tab).iter().any(|r| r.risky) {
            out.push(Action::Apply);
        }
        if !self.original {
            out.push(Action::Back);
        }
        out
    }

    /// How many buttons the screen has under its rows.
    pub(super) fn footer_count(&self) -> usize {
        if self.hub.is_some() {
            self.actions().len()
        } else {
            super::LABELS.len()
        }
    }

    /// What button `i` says.
    pub(super) fn footer_label(&self, i: usize) -> String {
        let Some(hub) = &self.hub else {
            let name = super::LABELS.get(i).copied().unwrap_or_default();
            return if i == 0 && self.screen.has_changes() {
                format!("{name} ({})", self.screen.changed().len())
            } else {
                name.to_owned()
            };
        };
        match self.actions().get(i) {
            Some(Action::Link(page)) => hub.pages[*page].title.clone(),
            Some(Action::AutoDetect) => hub.buttons.auto_detect.clone(),
            Some(Action::Host) => self
                .host_button
                .as_ref()
                .map(|(_, label)| label.clone())
                .unwrap_or_default(),
            Some(Action::Defaults) => hub.buttons.defaults.clone(),
            Some(Action::Apply) if self.screen.has_changes() => {
                format!("{} ({})", hub.buttons.apply, self.screen.changed().len())
            }
            Some(Action::Apply) => hub.buttons.apply.clone(),
            Some(Action::Back) => hub.buttons.back.clone(),
            None => String::new(),
        }
    }

    pub(super) fn press_hub_footer(&mut self, i: usize) -> PanelOutcome {
        match self.actions().get(i).copied() {
            Some(Action::Link(page)) => {
                if self.page_waits() {
                    self.ask(Asking::Leave(Then::Open(page)));
                } else {
                    self.open_page(page);
                }
                PanelOutcome::NONE
            }
            Some(Action::AutoDetect) => PanelOutcome::AUTO_DETECT,
            Some(Action::Host) => PanelOutcome::HOST_BUTTON,
            Some(Action::Defaults) => {
                self.ask(Asking::Defaults);
                PanelOutcome::NONE
            }
            Some(Action::Apply) => {
                self.ask(Asking::Apply);
                PanelOutcome::NONE
            }
            Some(Action::Back) => self.hub_back(),
            None => PanelOutcome::NONE,
        }
    }

    /// Every row of this page at its default, applied the way Apply does (a display change then asks before it stays).
    pub(super) fn defaults_of_page(&mut self) -> PanelOutcome {
        let ids: Vec<String> = self
            .screen
            .rows_in(self.screen.tab())
            .iter()
            .map(|r| r.id.clone())
            .collect();
        for id in ids {
            if self.screen.reset_row(&id).is_err() {
                return PanelOutcome::NONE;
            }
        }
        self.apply_pending()
    }

    // ------------------------------------------------------------------ pages

    /// Show page `page` (the focus on its first row).
    fn open_page(&mut self, page: usize) {
        let Some(tab) = self
            .hub
            .as_ref()
            .and_then(|h| h.pages.get(page))
            .map(|p| p.tab)
        else {
            return;
        };
        self.screen.select_tab(tab);
        self.page = page;
        self.scroll = 0;
        self.focus_first_row();
    }

    /// The hub's link number `i` was chosen.
    pub(super) fn open_hub_entry(&mut self, i: usize) -> PanelOutcome {
        if let Some(&page) = self.hub.as_ref().and_then(|h| h.entries.get(i)) {
            self.open_page(page);
        }
        PanelOutcome::NONE
    }

    /// Back: from a page to what opened it, from the hub out of the options screen. A page with edits still waiting for Apply asks first, as the original's
    /// video page does (T10-092).
    pub(super) fn hub_back(&mut self) -> PanelOutcome {
        if self.hub.is_none() {
            return PanelOutcome::NONE;
        }
        if self.on_hub() {
            self.screen.revert();
            return PanelOutcome::CLOSE;
        }
        if self.page_waits() {
            self.ask(Asking::Leave(Then::Leave));
        } else {
            self.go_on(Then::Leave);
        }
        PanelOutcome::NONE
    }

    /// Whether the page that shows has edits waiting for Apply (only the rows that apply later, the display mode and the resolution, can).
    fn page_waits(&self) -> bool {
        let tab = self
            .hub
            .as_ref()
            .and_then(|h| h.pages.get(self.page))
            .map_or_else(|| self.screen.tab(), |p| p.tab);
        self.screen.changed_in_tab(tab) > 0
    }

    /// Leave the page (what is still pending is dropped) or open the page that links from it.
    fn go_on(&mut self, then: Then) {
        match then {
            Then::Open(page) => self.open_page(page),
            Then::Leave => {
                let Some(hub) = &self.hub else {
                    return;
                };
                let from = self.page;
                // The page the screen was opened on has nothing behind it, though another page may link to it.
                let parent = hub.parent_of(from).filter(|_| self.direct != Some(from));
                let entry = hub.entries.iter().position(|&e| e == from);
                self.screen.revert();
                self.scroll = 0;
                if let Some(parent) = parent {
                    self.open_page(parent);
                    if let Some(at) = self.actions().iter().position(|a| *a == Action::Link(from)) {
                        self.slot = Slot::Footer(at);
                    }
                } else {
                    self.slot = Slot::Hub(entry.unwrap_or(0));
                }
            }
        }
    }

    /// What was waiting for the keep-these-settings countdown to end goes on.
    pub(super) fn go_on_after_confirm(&mut self) {
        if let Some(then) = self.after_confirm.take() {
            self.go_on(then);
        }
    }

    // ------------------------------------------------------------------ the question

    /// Open a question with the focus on "No", as the original's popups open.
    pub(super) fn ask(&mut self, what: Asking) {
        let question = match what {
            Asking::Leave(_) => Question::ApplyChanges,
            Asking::Apply => Question::ApplySettings,
            Asking::Defaults => Question::RestoreDefaults,
        };
        self.asking = Some((Asked::new(question), what));
    }

    /// The open question, for the skin that draws it.
    pub fn question(&self) -> Option<QuestionView> {
        self.asking.as_ref().map(|(asked, _)| asked.view())
    }

    /// Which button of the open question has the focus: `Some(true)` is "yes".
    pub fn question_focus(&self) -> Option<bool> {
        self.asking.as_ref().map(|(asked, _)| asked.yes_focused())
    }

    /// One input while the question is open, and what its answer does (see [`Asking`]). A display change that Yes applies then asks whether to keep it;
    /// a page left waits for that answer before it goes on.
    pub(super) fn answer_question(&mut self, input: UiInput) -> PanelOutcome {
        let Some((mut asked, what)) = self.asking else {
            return PanelOutcome::NONE;
        };
        match asked.handle(input) {
            Answer::Open => {
                self.asking = Some((asked, what));
                PanelOutcome::NONE
            }
            answer => {
                self.asking = None;
                let yes = answer == Answer::Yes;
                match what {
                    Asking::Leave(then) => {
                        if !yes {
                            self.screen.revert();
                            self.go_on(then);
                            return PanelOutcome::NONE;
                        }
                        let outcome = self.apply_pending();
                        if self.screen.is_confirming() {
                            self.after_confirm = Some(then);
                        } else {
                            self.go_on(then);
                        }
                        outcome
                    }
                    Asking::Apply => {
                        if yes {
                            self.apply_pending()
                        } else {
                            self.screen.revert();
                            PanelOutcome::NONE
                        }
                    }
                    Asking::Defaults => {
                        if yes {
                            if self.hub.is_some() {
                                self.defaults_of_page()
                            } else {
                                self.defaults_all()
                            }
                        } else {
                            PanelOutcome::NONE
                        }
                    }
                }
            }
        }
    }

    /// The question in the placeholder look: the screen shaded, a box, the lines, and the two buttons.
    pub(super) fn draw_question(question: &QuestionView, list: &mut crate::draw::DrawList) {
        list.quads.push(Quad {
            rect: Rect {
                x: 0.0,
                y: 0.0,
                w: crate::geometry::CANVAS_W,
                h: crate::geometry::CANVAS_H,
            },
            color: theme::SHADE,
        });
        list.quads.push(Quad {
            rect: question.panel,
            color: theme::TRACK,
        });
        let centre = question.panel.x + question.panel.w / 2.0;
        for (i, line) in question.lines.iter().enumerate() {
            list.texts.push(TextRun {
                pos: Vec2 {
                    x: centre,
                    y: question.panel.y + 20.0 * SY + 40.0 * i as f32,
                },
                text: (*line).into(),
                size: 32.0,
                color: theme::TEXT,
                align: TextAlign::Center,
                wrap: None,
                spans: Vec::new(),
            });
        }
        for (rect, label, focused) in [
            (question.yes, "Yes", question.yes_focused),
            (question.no, "No", !question.yes_focused),
        ] {
            list.quads.push(Quad {
                rect,
                color: if focused { theme::FOCUSED } else { theme::IDLE },
            });
            list.texts.push(TextRun {
                pos: Vec2 {
                    x: rect.x + rect.w / 2.0,
                    y: rect.y + 4.0 * SY,
                },
                text: label.into(),
                size: 32.0,
                color: theme::TEXT,
                align: TextAlign::Center,
                wrap: None,
                spans: Vec::new(),
            });
        }
    }

    /// One input on the hub's page or on a page of rows.
    pub(super) fn handle_hub_nav(&mut self, n: NavInput) -> PanelOutcome {
        let entries = self.hub.as_ref().map_or(0, |h| h.entries.len()).max(1);
        match (self.slot, n) {
            (_, NavInput::Back) => self.hub_back(),
            (Slot::Hub(i), NavInput::Up) => {
                self.slot = Slot::Hub((i + entries - 1) % entries);
                PanelOutcome::NONE
            }
            (Slot::Hub(i), NavInput::Down) => {
                self.slot = Slot::Hub((i + 1) % entries);
                PanelOutcome::NONE
            }
            (Slot::Hub(i), NavInput::Activate) => self.open_hub_entry(i),
            (Slot::Hub(_) | Slot::Tabs, _) => PanelOutcome::NONE,
            (Slot::Row, NavInput::Up) => {
                if self.row_index() == 0 {
                    self.focus_footer(true);
                } else {
                    let _ = self.screen.press(NavInput::Up);
                }
                PanelOutcome::NONE
            }
            (Slot::Row, NavInput::Down) => {
                if self.row_index() + 1 >= self.rows_in_tab() {
                    self.focus_footer(false);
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
                self.slot = Slot::Footer((i + 1).min(self.footer_count().saturating_sub(1)));
                PanelOutcome::NONE
            }
            (Slot::Footer(_), NavInput::Up) => {
                self.focus_last_row();
                PanelOutcome::NONE
            }
            (Slot::Footer(_), NavInput::Down) => {
                self.focus_first_row();
                PanelOutcome::NONE
            }
            (Slot::Footer(i), NavInput::Activate) => self.press_hub_footer(i),
        }
    }

    /// The focus to the buttons under the rows: the last (`true`) or the first.
    fn focus_footer(&mut self, last: bool) {
        let n = self.footer_count();
        self.slot = Slot::Footer(if last { n.saturating_sub(1) } else { 0 });
    }
}
