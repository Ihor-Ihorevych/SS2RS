//! The multiplayer screens of the main menu (T08-044, in the original's shape since T10-150): host a game or join
//! one, starting what `--host` / `--connect` / `--name` start.
//!
//! The pages follow the original's screens: the hub (**MULTIPLAYER**: find a match, create a new match, specify a
//! server, the player's name), the games on the network (**GAME HOSTS**, `CMSServerList`), what is asked before hosting
//! (**SESSION SETTINGS**, `CMSSessionSettings`: the most players, the port, the name) and the level list (**SELECT
//! LEVEL**, `CMSSelectSessionLevel`), where choosing a level starts the game. A joining player picks no level: the host
//! announces its own (T08-049). Text is typed in the original's "Enter name" popup and a problem is told in its "OK"
//! popup. The screens know nothing of the network: they hand back a [`CoopRequest`].
//!
//! The host draws [`CoopMenu::view`] with `MenuSkin::draw_coop`, or [`CoopMenu::draw`] without the game's pictures.

use std::borrow::Cow;

use ss2_core::input::NavInput;

use crate::coop_addr;
use crate::data_wizard::WizardInput;
use crate::draw::{DrawList, Quad, TextAlign, TextRun};
use crate::finger;
use crate::geometry::{CANVAS_H, CANVAS_W, Rect, Vec2};
use crate::level_select::PickerEntry;
use crate::menu::UiInput;
use crate::name_entry::{NameAnswer, NameEntry, NameView};
use crate::notice::{Notice, NoticeView};
use crate::side_actions::Side;
use crate::slot_screen::RowView;
use crate::theme;

/// The port `--host` listens on when none is given.
pub const DEFAULT_PORT: u16 = 25600;
/// The longest player name, in characters.
pub const MAX_NAME_CHARS: usize = 16;
/// The longest address, in characters.
pub const MAX_ADDRESS_CHARS: usize = 64;
/// The longest password, in characters (the session's limit is 128 bytes).
pub const MAX_PASSWORD_CHARS: usize = 24;

/// Canvas units per unit of the original's 640 by 480 screen, across and down.
const SX: f32 = CANVAS_W / 640.0;
const SY: f32 = CANVAS_H / 480.0;

/// The difficulties, as `CMSCooperativeSettings` names them.
const DIFFICULTIES: [&str; 5] = ["TOURIST", "EASY", "NORMAL", "HARD", "SERIOUS"];

/// A rule of the game a host sets before it starts (T10-151): the app says which there are and reads their values from
/// [`CoopRequest::rules`], in the same order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CoopRule {
    /// What the row says.
    pub label: &'static str,
    /// Whether it is about items: those have a page of their own, as in the original.
    pub items: bool,
    /// The value: 0 or 1 of a yes/no rule, else a number of `unit`s.
    pub value: u8,
    /// The least and the most of `value`, and what one of it is worth; `None` for a yes/no rule.
    pub range: Option<(u8, u8, u8)>,
}

impl CoopRule {
    fn text(&self) -> String {
        match self.range {
            Some((.., unit)) => (u16::from(self.value) * u16::from(unit)).to_string(),
            None if self.value == 0 => "NO".to_owned(),
            None => "YES".to_owned(),
        }
    }
}

/// What the player chose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoopRequest {
    /// Host (true) or join (false).
    pub host: bool,
    /// The level id the host starts on (empty for a join: the host's level is loaded).
    pub level: String,
    /// The port to listen on (host).
    pub port: u16,
    /// The most players, the host included (host).
    pub max_players: u8,
    /// The difficulty (host), 0 (Tourist) to 4 (Serious).
    pub difficulty: u8,
    /// The host to join, as typed (join); the app adds the default port.
    pub address: String,
    /// The password of the game (T08-090), to set (host) or to join with; empty for none.
    pub password: String,
    /// The player's name.
    pub name: String,
    /// Which of the characters ([`CoopMenu::set_characters`]) the player looks like.
    pub character: usize,
    /// The values of the rules (host), in the order of [`CoopMenu::set_rules`].
    pub rules: Vec<u8>,
}

/// A game the network search found (T08-019b), listed under GAME HOSTS.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundGame {
    /// Where to join, `ADDRESS:PORT`.
    pub address: String,
    /// The host's name.
    pub name: String,
    /// The level id the host plays.
    pub level: String,
    /// Players now.
    pub players: u8,
    /// Player slots.
    pub max_players: u8,
    /// Whether it asks for a password.
    pub locked: bool,
    /// Whether this build can talk to it.
    pub build: Build,
}

/// How a found game's build compares with this one (T08-080).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Build {
    /// The two can play together.
    Same,
    /// The host runs an older build.
    Older,
    /// The host runs a newer build.
    Newer,
    /// The versions agree but the message formats do not: not from the same source.
    Other,
    /// The same build, but the host plays with other mods than this game does (T13-006): another mod, another version of one, or
    /// another order. The host would refuse the join.
    OtherMods,
}

/// What the app must do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CoopMenuCommand {
    /// Read the clipboard and hand it to [`CoopMenu::paste_address`].
    Paste,
    /// Start the game as asked.
    Start(CoopRequest),
    /// Back to the main menu.
    Back,
}

/// Which screen is up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Hub,
    Hosts,
    Session,
    /// `CMSCooperativeSettings`.
    Rules,
    /// `CMSCooperativeItemSettings`.
    ItemRules,
    Levels,
    /// Who the player looks like (T09-783): the names; the app shows the one with the focus.
    Characters,
}

/// An entry of the hub or of the session settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    FindMatch,
    CreateMatch,
    SpecifyServer,
    /// T08-086: the clipboard as the address (a touch screen has no Ctrl+V).
    Paste,
    Name,
    /// Who the player looks like (T09-009).
    Character,
    Difficulty,
    MaxPlayers,
    Port,
    /// The password of the game to host (T08-090).
    Password,
    CoopSettings,
    ItemSettings,
    /// One of the rules, by its number.
    Rule(usize),
    SelectLevel,
}

/// What a typing popup is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Address,
    Name,
    Port,
    /// The password of the game to host.
    Password,
    /// The password of the game to join.
    JoinPassword,
}

/// The popup over the page, if one is up.
#[derive(Clone, Debug)]
enum Popup {
    Typing(NameEntry, Field),
    /// A message, and what to ask again (with the text as it was typed) once it is answered.
    Notice(Notice, Option<(Field, String)>),
}

/// What the pointer went down on, until it is released.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    Item(usize),
    Back,
    SpecifyIp,
    CreateMatch,
}

/// A centred link, or an action of the button bar.
#[derive(Clone, Debug, PartialEq)]
pub struct LinkView {
    /// Where it is, in canvas units.
    pub rect: Rect,
    /// Its text.
    pub label: String,
    /// Whether it has the focus.
    pub focused: bool,
    /// How far under the top of `rect` the words stand: nothing in the original's layout, half of what a finger's taller link has
    /// more (T03-106).
    pub lift: f32,
}

/// A setting: a label with its value.
#[derive(Clone, Debug, PartialEq)]
pub struct SettingView {
    /// Where it is, in canvas units.
    pub rect: Rect,
    /// The setting's name.
    pub label: &'static str,
    /// Its value.
    pub value: String,
    /// Left and Right change it, and there is a lower value.
    pub can_decrease: bool,
    /// See `can_decrease`.
    pub can_increase: bool,
    /// Whether it has the focus.
    pub focused: bool,
}

/// Everything a skin needs to draw the page; the pointer uses the same rectangles.
#[derive(Clone, Debug, Default)]
pub struct CoopView {
    /// The caption of the original's screen.
    pub caption: &'static str,
    /// The centred links.
    pub links: Vec<LinkView>,
    /// The settings.
    pub rows: Vec<SettingView>,
    /// The rows of the list in view.
    pub list: Vec<RowView>,
    /// Whether the list goes on above and below.
    pub more_above: bool,
    /// See `more_above`.
    pub more_below: bool,
    /// Small lines of help.
    pub hints: Vec<String>,
    /// Where the first of them is, in the original's units.
    pub hints_y: f32,
    /// What else the button bar offers between "back" and "select".
    pub actions: Vec<LinkView>,
    /// The typing popup, if it is up.
    pub naming: Option<NameView>,
    /// The "OK" message, if there is one.
    pub notice: Option<NoticeView>,
}

/// Reads a port from 1 to 65535.
///
/// # Errors
/// What is wrong with the text.
pub fn parse_port(text: &str) -> Result<u16, &'static str> {
    text.trim()
        .parse::<u16>()
        .ok()
        .filter(|p| *p != 0)
        .ok_or("The port is a number from 1 to 65535")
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

/// The number a campaign level's id starts with (`1_1` of `1_1_jungle`), empty for the others.
fn level_number(id: &str) -> String {
    let mut parts = id.split('_');
    match (parts.next(), parts.next()) {
        (Some(a), Some(b)) if a.parse::<u8>().is_ok() && b.parse::<u8>().is_ok() => {
            format!("{a}_{b}")
        }
        _ => String::new(),
    }
}

/// The "back" entry of the button bar, for the pointer.
fn back_rect() -> Rect {
    crate::side_actions::bar_back(crate::side_actions::BAR_LEFT)
}

/// The multiplayer screens. See the module documentation.
#[derive(Clone, Debug)]
pub struct CoopMenu {
    levels: Vec<PickerEntry>,
    level: usize,
    port: u16,
    max_players: u8,
    /// The least and the most of `max_players`.
    player_limits: (u8, u8),
    /// An index into [`DIFFICULTIES`].
    difficulty: u8,
    address: String,
    /// The password of a game hosted here, and the one typed for a game to join.
    password: String,
    join_password: String,
    name: String,
    page: Page,
    /// Where Back of the session settings goes.
    session_from: Page,
    focus: usize,
    /// The first row in view of the page's list.
    scroll: usize,
    popup: Option<Popup>,
    pressed: Option<Hit>,
    /// The LAN addresses of this machine, for the session settings (T08-062).
    own_addresses: Vec<std::net::Ipv4Addr>,
    /// The games on the network (T08-019b).
    games: Vec<FoundGame>,
    /// Whether the hub has the paste entry.
    paste_button: bool,
    /// What a finger's drag left of a row.
    pan_rest: f32,
    /// The rules on the two pages of settings.
    rules: Vec<CoopRule>,
    /// The names of the characters to choose from, and the chosen one.
    characters: Vec<String>,
    character: u8,
    /// Opened on the page of characters alone (T10-095): choosing one, or Back, leaves the screen.
    alone: bool,
}

impl CoopMenu {
    /// The screens offering `levels`, the list starting on `default_level` when it is one of them.
    pub fn new(levels: Vec<PickerEntry>, default_level: &str, name: &str) -> Self {
        let level = levels
            .iter()
            .position(|l| l.id.eq_ignore_ascii_case(default_level))
            .unwrap_or(0);
        Self {
            levels,
            level,
            port: DEFAULT_PORT,
            max_players: 4,
            player_limits: (2, 16),
            difficulty: 2,
            address: String::new(),
            password: String::new(),
            join_password: String::new(),
            name: name.chars().take(MAX_NAME_CHARS).collect(),
            page: Page::Hub,
            session_from: Page::Hub,
            focus: 0,
            scroll: 0,
            popup: None,
            pressed: None,
            own_addresses: Vec::new(),
            games: Vec::new(),
            paste_button: false,
            pan_rest: 0.0,
            rules: Vec::new(),
            characters: Vec::new(),
            character: 0,
            alone: false,
        }
    }

    /// Show the page of characters and nothing else (T10-095, the profile settings' "multiplayer characters"): choosing one, or Back, gives
    /// [`CoopMenuCommand::Back`], and [`CoopMenu::chosen_character`] says which one is chosen.
    pub fn pick_character_only(&mut self) {
        self.alone = true;
        self.open(Page::Characters);
    }

    /// The character chosen so far (an index into the names given to [`CoopMenu::set_characters`]).
    pub fn chosen_character(&self) -> usize {
        usize::from(self.character)
    }

    /// The characters a player can look like and the one chosen (at most 256; no row with fewer than two).
    pub fn set_characters(&mut self, mut names: Vec<String>, chosen: usize) {
        names.truncate(256);
        self.character = if chosen < names.len() {
            chosen as u8
        } else {
            0
        };
        self.characters = names;
    }

    /// The rules offered to a host.
    pub fn set_rules(&mut self, rules: Vec<CoopRule>) {
        self.rules = rules;
    }

    /// The port offered to a host (the options screen's host port).
    pub fn set_port(&mut self, port: u16) {
        self.port = port;
    }

    /// The most players offered to a host, and the least and the most of it.
    pub fn set_max_players(&mut self, players: u8, limits: (u8, u8)) {
        self.player_limits = (limits.0, limits.1.max(limits.0));
        self.max_players = players.clamp(limits.0, limits.1.max(limits.0));
    }

    /// The difficulty offered to a host, 0 (Tourist) to 4 (Serious).
    pub fn set_difficulty(&mut self, difficulty: u8) {
        self.difficulty = difficulty.min(DIFFICULTIES.len() as u8 - 1);
    }

    /// The addresses of this machine that others can join (already filtered, see [`coop_addr::usable_lan`]); the session
    /// settings show them with the port.
    pub fn set_own_addresses(&mut self, addrs: Vec<std::net::Ipv4Addr>) {
        self.own_addresses = addrs;
    }

    /// Whether the list of games is up (the app searches the network then).
    pub fn joining(&self) -> bool {
        self.page == Page::Hosts
    }

    /// Replaces the list of found games. The focus stays on the same game when it is still there.
    pub fn set_found_games(&mut self, games: Vec<FoundGame>) {
        let old = std::mem::replace(&mut self.games, games);
        if self.page != Page::Hosts {
            return;
        }
        let games = &self.games;
        let follow = |i: usize| {
            old.get(i)
                .and_then(|g| games.iter().position(|n| n.address == g.address))
        };
        let focus = follow(self.focus).unwrap_or(0);
        // A press on a game that moved must not join the one that took its place.
        if let Some(Hit::Item(i)) = self.pressed {
            self.pressed = follow(i).map(Hit::Item);
        }
        self.set_focus(focus);
    }

    /// The last address typed in an earlier run (T08-062), on offer when the server is specified.
    pub fn set_remembered_address(&mut self, address: &str) {
        self.address = address.to_owned();
    }

    /// The password offered to a host: the one of the game hosted before.
    pub fn set_password(&mut self, password: &str) {
        self.password = password.to_owned();
    }

    /// Opens on the hub and asks for the password of the game at the remembered address (T08-090); `tried` is what was
    /// typed for it before.
    pub fn ask_join_password(&mut self, tried: &str) {
        self.open(Page::Hub);
        self.set_focus(2);
        if tried.is_empty() {
            self.ask(Field::JoinPassword, "");
        } else {
            let retry = Some((Field::JoinPassword, tried.to_owned()));
            self.tell("Wrong password.", retry);
        }
    }

    /// Shows a paste entry on the hub (T08-086, for a machine without a keyboard).
    pub fn set_paste_button(&mut self, on: bool) {
        self.paste_button = on;
    }

    /// The clipboard's text as the server's address ([`CoopMenuCommand::Paste`]): it is shown to be accepted.
    pub fn paste_address(&mut self, text: Option<&str>) {
        match text.map(str::trim).filter(|t| !t.is_empty()) {
            Some(text) => self.ask(Field::Address, text),
            None => self.tell("There is no text on the clipboard.", None),
        }
    }

    /// Opens on the hub with a message: why the last connection failed.
    pub fn show_join_problem(&mut self, text: &str) {
        self.open(Page::Hub);
        self.focus = self
            .entries()
            .iter()
            .position(|e| *e == Entry::SpecifyServer)
            .unwrap_or(0);
        self.tell(text, None);
    }

    /// Opens on the hub with the focus on the server address and no message: where a player who gave up a join is put back, with
    /// the address they typed still there (T08-145).
    pub fn show_join_form(&mut self) {
        self.open(Page::Hub);
        self.focus = self
            .entries()
            .iter()
            .position(|e| *e == Entry::SpecifyServer)
            .unwrap_or(0);
    }

    /// Opens on the settings of the game to host with a message and the focus on the port: why the game could not be hosted
    /// (T08-145). Everything the player chose stays.
    pub fn show_host_problem(&mut self, text: &str) {
        self.open(Page::Session);
        self.focus = self
            .entries()
            .iter()
            .position(|e| *e == Entry::Port)
            .unwrap_or(0);
        self.tell(text, None);
    }

    /// Whether the settings of a game to host are what shows.
    pub fn hosting_page(&self) -> bool {
        self.page == Page::Session
    }

    /// Whether text is being typed (the keyboard types then).
    pub fn typing(&self) -> bool {
        matches!(self.popup, Some(Popup::Typing(..)))
    }

    /// Whether the text being typed is a server's address or a port (T03-146): only Latin letters make sense there, so the
    /// keyboard on the screen offers no Russian page. A name and a password may be in any letters.
    pub fn typing_latin_only(&self) -> bool {
        matches!(
            self.popup,
            Some(Popup::Typing(_, Field::Address | Field::Port))
        )
    }

    /// The level as the player knows it, or the id when this build does not list it.
    fn level_label<'a>(&'a self, id: &'a str) -> &'a str {
        self.levels
            .iter()
            .find(|l| l.id.eq_ignore_ascii_case(id) && !l.label.is_empty())
            .map_or(id, |l| &l.label)
    }

    fn entries(&self) -> Vec<Entry> {
        match self.page {
            Page::Hub => {
                let mut entries = vec![Entry::FindMatch, Entry::CreateMatch, Entry::SpecifyServer];
                if self.paste_button {
                    entries.push(Entry::Paste);
                }
                entries.push(Entry::Name);
                if self.characters.len() > 1 {
                    entries.push(Entry::Character);
                }
                entries
            }
            Page::Session => vec![
                Entry::Difficulty,
                Entry::MaxPlayers,
                Entry::Port,
                Entry::Password,
                Entry::Name,
                Entry::CoopSettings,
                Entry::ItemSettings,
                Entry::SelectLevel,
            ],
            Page::Rules | Page::ItemRules => {
                let items = self.page == Page::ItemRules;
                let on_page = |&i: &usize| self.rules[i].items == items;
                let all = 0..self.rules.len();
                all.filter(on_page).map(Entry::Rule).collect()
            }
            Page::Hosts | Page::Levels | Page::Characters => Vec::new(),
        }
    }

    fn count(&self) -> usize {
        match self.page {
            Page::Hosts => self.games.len(),
            Page::Levels => self.levels.len(),
            Page::Characters => self.characters.len(),
            Page::Hub | Page::Session | Page::Rules | Page::ItemRules => self.entries().len(),
        }
    }

    /// How many rows of the page's list are in view (the gadgets of the original are 257 and 256 units high). A finger's rows
    /// are taller, so fewer fit, and the pages that show all of their rows then scroll too (T03-106).
    fn visible(&self) -> usize {
        let base = match self.page {
            Page::Hosts => 12,
            Page::Levels | Page::Characters => 10,
            Page::Hub | Page::Session | Page::Rules | Page::ItemRules => usize::MAX,
        };
        let (top, pitch, bottom) = self.grid();
        match finger::press() {
            Some(press) if press > pitch => {
                (((bottom - top) / press).floor() as usize).clamp(2, base)
            }
            _ => base,
        }
    }

    /// Where the page's rows start, how far apart they are in the original's layout and the lowest a row may reach with a
    /// finger (canvas units): the session page leaves room for the lines under it.
    fn grid(&self) -> (f32, f32, f32) {
        let (top, pitch, bottom) = match self.page {
            Page::Hub => (143.0 * SY, 30.0 * SY, 890.0),
            Page::Hosts => (132.0 * SY, 20.0 * SY, 890.0),
            Page::Session => (148.0 * SY, 27.0 * SY, 800.0),
            Page::Rules | Page::ItemRules => (152.0 * SY, 30.0 * SY, 890.0),
            Page::Levels | Page::Characters => (122.0 * SY, 25.0 * SY, 890.0),
        };
        (top, pitch, bottom)
    }

    /// `rect`, the original's place of the row in view slot `slot`, as a finger needs it: as tall, on a taller pitch.
    fn for_finger(&self, rect: Rect, slot: usize) -> Rect {
        let (_, pitch, _) = self.grid();
        match finger::press() {
            Some(press) if press > pitch => Rect {
                y: rect.y - slot as f32 * pitch + slot as f32 * press,
                h: finger::row_height(pitch, rect.h),
                ..rect
            },
            _ => rect,
        }
    }

    /// Where a tap at `p` goes (T03-072, T03-106): a near miss of a row counts for the row, up to `reach` canvas units, as in
    /// the lists of the other screens. Not while a popup is up, and never across the bar's buttons.
    pub fn snap_tap(&self, p: Vec2, reach: f32) -> Vec2 {
        if self.popup.is_some() {
            return p;
        }
        let first = self.scroll;
        let last = self.count().min(first.saturating_add(self.visible()));
        let rows = (first..last).filter_map(|i| self.rect_of(i));
        let mut buttons = vec![back_rect()];
        if self.page == Page::Hosts {
            buttons.extend(Side::ALL.map(Side::rect));
        }
        crate::tap_snap::snap(p, reach, rows, &buttons)
    }

    /// Where item `index` is; `None` when it is scrolled out of view.
    fn rect_of(&self, index: usize) -> Option<Rect> {
        let slot = index.checked_sub(self.scroll)?;
        if slot >= self.visible() {
            return None;
        }
        let y = slot as f32;
        let rect = match self.page {
            // The links of `cmsgamespy` are 30 apart from 159; the text starts 16 above a link's middle.
            Page::Hub
                if matches!(
                    self.entries().get(index),
                    Some(Entry::Name | Entry::Character)
                ) =>
            {
                stretched(120.0, 147.0 + 30.0 * y, 400.0, 24.0)
            }
            Page::Hub => stretched(95.0, 143.0 + 30.0 * y, 450.0, 30.0),
            Page::Hosts => stretched(50.0, 132.0 + 20.0 * y, 523.0, 19.0),
            // One row more than the original's page: closer together.
            Page::Session => stretched(54.5, 148.0 + 27.0 * y, 531.0, 25.0),
            Page::Rules | Page::ItemRules => stretched(54.5, 152.0 + 30.0 * y, 531.0, 26.0),
            Page::Levels => stretched(51.0, 122.0 + 25.0 * y, 539.0, 24.0),
            Page::Characters => stretched(51.0, 122.0 + 25.0 * y, 165.0, 24.0),
        };
        Some(self.for_finger(rect, slot))
    }

    fn hit_at(&self, p: Vec2) -> Option<Hit> {
        if back_rect().contains(p) {
            return Some(Hit::Back);
        }
        if self.page == Page::Hosts {
            match Side::at(p) {
                Some(Side::First) => return Some(Hit::SpecifyIp),
                Some(Side::Second) => return Some(Hit::CreateMatch),
                None => {}
            }
        }
        let first = self.scroll;
        let last = self.count().min(first.saturating_add(self.visible()));
        (first..last)
            .find(|&i| self.rect_of(i).is_some_and(|r| r.contains(p)))
            .map(Hit::Item)
    }

    fn open(&mut self, page: Page) {
        self.page = page;
        self.popup = None;
        self.pressed = None;
        self.scroll = 0;
        self.pan_rest = 0.0;
        self.set_focus(match page {
            Page::Levels => self.level,
            Page::Characters => usize::from(self.character),
            _ => 0,
        });
    }

    fn set_focus(&mut self, index: usize) {
        self.focus = index.min(self.count().saturating_sub(1));
        let visible = self.visible();
        if self.focus < self.scroll {
            self.scroll = self.focus;
        } else if self.focus - self.scroll >= visible {
            self.scroll = self.focus + 1 - visible;
        }
        self.scroll = self.scroll.min(self.count().saturating_sub(visible));
    }

    fn step(&mut self, delta: isize) {
        let n = self.count() as isize;
        if n > 0 {
            self.set_focus((self.focus as isize + delta).rem_euclid(n) as usize);
        }
    }

    /// The character with the focus while one is being chosen: the app draws it beside the list.
    pub fn shown_character(&self) -> Option<usize> {
        (self.page == Page::Characters && self.popup.is_none()).then_some(self.focus)
    }

    /// Whether a finger can drag the page's list.
    pub fn scrollable(&self) -> bool {
        self.popup.is_none() && self.count() > self.visible()
    }

    /// Scroll by a finger dragging the list: the rows follow it, `canvas_dy` canvas units down when positive.
    pub fn pan(&mut self, canvas_dy: f32) {
        if !self.scrollable() || !canvas_dy.is_finite() {
            return;
        }
        let pitch = finger::pitch(if self.page == Page::Hosts { 20.0 } else { 25.0 } * SY);
        self.pan_rest -= canvas_dy / pitch;
        let rows = self.pan_rest.trunc();
        self.pan_rest -= rows;
        let most = self.count().saturating_sub(self.visible()) as isize;
        self.scroll = (self.scroll as isize + rows as isize).clamp(0, most) as usize;
        self.focus = self
            .focus
            .clamp(self.scroll, self.scroll + self.visible() - 1);
    }

    /// Asks for `field` with `text` typed in.
    fn ask(&mut self, field: Field, text: &str) {
        let (title, limit) = match field {
            Field::Address => ("Specify server address", MAX_ADDRESS_CHARS),
            Field::Name => ("Enter name", MAX_NAME_CHARS),
            Field::Port => ("Port (UDP)", 5),
            Field::Password => ("Password (empty: none)", MAX_PASSWORD_CHARS),
            Field::JoinPassword => ("Enter the password", MAX_PASSWORD_CHARS),
        };
        self.pressed = None;
        self.popup = Some(Popup::Typing(NameEntry::limited(title, text, limit), field));
    }

    fn tell(&mut self, text: &str, retry: Option<(Field, String)>) {
        self.pressed = None;
        self.popup = Some(Popup::Notice(Notice::new(text), retry));
    }

    fn start(&self, host: bool, level: &str) -> CoopMenuCommand {
        CoopMenuCommand::Start(CoopRequest {
            host,
            level: level.to_owned(),
            port: self.port,
            max_players: self.max_players,
            difficulty: self.difficulty,
            address: if host {
                String::new()
            } else {
                self.address.clone()
            },
            password: if host {
                self.password.clone()
            } else {
                self.join_password.clone()
            },
            name: self.name.clone(),
            character: usize::from(self.character),
            rules: if host {
                self.rules.iter().map(|r| r.value).collect()
            } else {
                Vec::new()
            },
        })
    }

    /// The player accepted `text` for `field`.
    fn accept(&mut self, field: Field, text: String) -> Option<CoopMenuCommand> {
        let problem = match field {
            Field::Address => match coop_addr::parse_address(&text, DEFAULT_PORT) {
                Ok(_) => {
                    self.address = text;
                    self.join_password.clear();
                    return Some(self.start(false, ""));
                }
                Err(e) => e.text(),
            },
            Field::Name if text.is_empty() => {
                crate::profile_screen::ProfileProblem::TooShort.message()
            }
            Field::Name => {
                self.name = text;
                return None;
            }
            Field::Password => {
                self.password = text;
                return None;
            }
            Field::JoinPassword => {
                self.join_password = text;
                return Some(self.start(false, ""));
            }
            Field::Port => match parse_port(&text) {
                Ok(port) => {
                    self.port = port;
                    return None;
                }
                Err(e) => e,
            },
        };
        self.tell(problem, Some((field, text)));
        None
    }

    fn change(&mut self, delta: i8) {
        if let Some(entry) = self.entries().get(self.focus).copied()
            && let Some((value, least, most)) = self.range(entry)
        {
            self.set_value(entry, value.saturating_add_signed(delta).clamp(least, most));
        }
    }

    /// The value of a setting that Left and Right change, with its least and most.
    fn range(&self, entry: Entry) -> Option<(u8, u8, u8)> {
        match entry {
            Entry::MaxPlayers => {
                Some((self.max_players, self.player_limits.0, self.player_limits.1))
            }
            Entry::Difficulty => Some((self.difficulty, 0, DIFFICULTIES.len() as u8 - 1)),
            Entry::Character => {
                let last = self.characters.len().saturating_sub(1);
                Some((self.character, 0, last as u8))
            }
            Entry::Rule(i) => {
                let rule = self.rules.get(i)?;
                let (least, most, _) = rule.range.unwrap_or((0, 1, 1));
                Some((rule.value, least, most))
            }
            _ => None,
        }
    }

    fn set_value(&mut self, entry: Entry, value: u8) {
        match entry {
            Entry::MaxPlayers => self.max_players = value,
            Entry::Difficulty => self.difficulty = value,
            Entry::Character => self.character = value,
            Entry::Rule(i) => self.rules[i].value = value,
            _ => {}
        }
    }

    fn activate(&mut self) -> Option<CoopMenuCommand> {
        match self.page {
            Page::Hosts => return self.join_game(self.focus),
            Page::Levels => {
                let id = self.levels.get(self.focus)?.id.clone();
                self.level = self.focus;
                return Some(self.start(true, &id));
            }
            Page::Characters => {
                self.character = u8::try_from(self.focus).unwrap_or(0);
                return self.back();
            }
            Page::Hub | Page::Session | Page::Rules | Page::ItemRules => {}
        }
        match *self.entries().get(self.focus)? {
            Entry::FindMatch => self.open(Page::Hosts),
            Entry::CreateMatch => self.create_match(),
            Entry::SpecifyServer => self.ask(Field::Address, &self.address.clone()),
            Entry::Paste => return Some(CoopMenuCommand::Paste),
            Entry::Name => self.ask(Field::Name, &self.name.clone()),
            Entry::Port => self.ask(Field::Port, &self.port.to_string()),
            Entry::Password => self.ask(Field::Password, &self.password.clone()),
            Entry::CoopSettings => self.open(Page::Rules),
            Entry::ItemSettings => self.open(Page::ItemRules),
            Entry::Character => self.open(Page::Characters),
            entry @ (Entry::Difficulty | Entry::MaxPlayers | Entry::Rule(_)) => {
                // Enter and a click on the value go round.
                if let Some((value, least, most)) = self.range(entry) {
                    self.set_value(entry, if value >= most { least } else { value + 1 });
                }
            }
            Entry::SelectLevel if self.levels.is_empty() => {
                self.tell("There are no levels to play.", None);
            }
            Entry::SelectLevel => self.open(Page::Levels),
        }
        None
    }

    /// A side action of the server list ([`Side`]), by the pad's button; `false` where there is none.
    pub fn side(&mut self, side: Side) -> bool {
        if self.page != Page::Hosts {
            return false;
        }
        match side {
            Side::First => self.specify_ip(),
            Side::Second => self.create_from_list(),
        }
    }

    /// The key of the server list's "specify IP"; `false` where there is no such action.
    pub fn specify_ip(&mut self) -> bool {
        let there = self.joining() && self.popup.is_none();
        if there {
            self.ask(Field::Address, &self.address.clone());
        }
        there
    }

    /// The key of the server list's "create match"; `false` where there is no such action.
    pub fn create_from_list(&mut self) -> bool {
        let there = self.joining() && self.popup.is_none();
        if there {
            self.create_match();
        }
        there
    }

    fn create_match(&mut self) {
        self.session_from = self.page;
        self.open(Page::Session);
    }

    fn join_game(&mut self, index: usize) -> Option<CoopMenuCommand> {
        let game = self.games.get(index)?;
        let fix = match game.build {
            Build::Same => None,
            Build::Older => Some("an older build. The host needs to update."),
            Build::Newer => Some("a newer build. Update this game."),
            Build::Other => Some("another build. Use the same one."),
            Build::OtherMods => None,
        };
        if game.build == Build::OtherMods {
            let text = format!(
                "Different mods: {} plays with other mods than you. Ask the host which mods are on and use the same ones, in the same order (MODS page of the main menu). If the host plays without mods, switch yours off.",
                game.name
            );
            self.tell(&text, None);
            return None;
        }
        if let Some(fix) = fix {
            let text = format!("Different version: {} runs {fix}", game.name);
            self.tell(&text, None);
            return None;
        }
        self.address = game.address.clone();
        self.join_password.clear();
        if game.locked {
            self.ask(Field::JoinPassword, "");
            return None;
        }
        Some(self.start(false, ""))
    }

    fn back(&mut self) -> Option<CoopMenuCommand> {
        match self.page {
            Page::Hub => return Some(CoopMenuCommand::Back),
            Page::Hosts => self.open(Page::Hub),
            Page::Session => {
                self.open(self.session_from);
                if self.page == Page::Hub {
                    self.focus = 1;
                }
            }
            Page::Characters if self.alone => return Some(CoopMenuCommand::Back),
            Page::Characters => {
                self.open(Page::Hub);
                let row = self.entries().iter().position(|e| *e == Entry::Character);
                self.set_focus(row.unwrap_or(0));
            }
            Page::Rules | Page::ItemRules | Page::Levels => {
                let from = match self.page {
                    Page::Rules => Entry::CoopSettings,
                    Page::ItemRules => Entry::ItemSettings,
                    _ => Entry::SelectLevel,
                };
                self.open(Page::Session);
                self.set_focus(self.entries().iter().position(|e| *e == from).unwrap_or(0));
            }
        }
        None
    }

    /// React to one input.
    pub fn handle(&mut self, input: WizardInput) -> Option<CoopMenuCommand> {
        match self.popup.take() {
            Some(Popup::Typing(mut entry, field)) => {
                let input = match input {
                    WizardInput::Text(text) if field == Field::Port => {
                        WizardInput::Text(text.chars().filter(char::is_ascii_digit).collect())
                    }
                    other => other,
                };
                return match entry.handle(input) {
                    NameAnswer::Open => {
                        self.popup = Some(Popup::Typing(entry, field));
                        None
                    }
                    NameAnswer::Accepted(text) => self.accept(field, text),
                    NameAnswer::Cancelled => None,
                };
            }
            Some(Popup::Notice(mut notice, retry)) => {
                let answered = matches!(input, WizardInput::Ui(ui) if notice.handle(ui));
                if !answered {
                    self.popup = Some(Popup::Notice(notice, retry));
                } else if let Some((field, text)) = retry {
                    self.ask(field, &text);
                }
                return None;
            }
            None => {}
        }
        let WizardInput::Ui(input) = input else {
            return None;
        };
        match input {
            UiInput::Nav(NavInput::Up) => self.step(-1),
            UiInput::Nav(NavInput::Down) => self.step(1),
            UiInput::Nav(NavInput::Left) => self.change(-1),
            UiInput::Nav(NavInput::Right) => self.change(1),
            UiInput::Nav(NavInput::Activate) => return self.activate(),
            UiInput::Nav(NavInput::Back) => return self.back(),
            UiInput::PointerMoved(p) => {
                if let Some(Hit::Item(i)) = self.hit_at(p) {
                    self.focus = i;
                }
            }
            UiInput::PointerPressed(p) => self.pressed = self.hit_at(p),
            UiInput::PointerReleased(p) => {
                let pressed = self.pressed.take()?;
                if Some(pressed) != self.hit_at(p) {
                    return None;
                }
                match pressed {
                    Hit::Back => return self.back(),
                    Hit::SpecifyIp => {
                        self.specify_ip();
                    }
                    Hit::CreateMatch => {
                        self.create_from_list();
                    }
                    Hit::Item(i) => {
                        self.focus = i;
                        // The arrows of a value lower and raise it.
                        let at = self.rect_of(i).map_or(0.0, |r| (p.x - r.x) / r.w);
                        if matches!(
                            self.entries().get(i),
                            Some(
                                Entry::Difficulty
                                    | Entry::MaxPlayers
                                    | Entry::Character
                                    | Entry::Rule(_)
                            )
                        ) && at > 0.62
                        {
                            if at < 0.74 {
                                self.change(-1);
                                return None;
                            } else if at > 0.87 {
                                self.change(1);
                                return None;
                            }
                        }
                        return self.activate();
                    }
                }
            }
        }
        None
    }

    /// What to draw.
    pub fn view(&self) -> CoopView {
        let mut view = CoopView {
            caption: match self.page {
                Page::Hub => "MULTIPLAYER",
                Page::Hosts => "GAME HOSTS",
                Page::Session => "SESSION SETTINGS",
                Page::Rules => "COOPERATIVE SETTINGS",
                Page::ItemRules => "COOPERATIVE ITEM SETTINGS",
                Page::Levels => "SELECT LEVEL",
                Page::Characters => "SELECT CHARACTER",
            },
            hints_y: 330.0,
            ..CoopView::default()
        };
        match &self.popup {
            Some(Popup::Typing(entry, _)) => view.naming = Some(entry.view()),
            Some(Popup::Notice(notice, _)) => view.notice = Some(notice.view()),
            None => {}
        }
        for (i, entry) in self.entries().into_iter().enumerate() {
            let Some(rect) = self.rect_of(i) else {
                continue;
            };
            let focused = i == self.focus;
            // The words keep their place in the middle of a taller link.
            let lift = (rect.h
                - finger::with_press(None, || self.rect_of(i)).map_or(rect.h, |r| r.h))
                / 2.0;
            let mut link = |label: &str| {
                view.links.push(LinkView {
                    rect,
                    label: label.to_owned(),
                    focused,
                    lift,
                });
            };
            let (label, value) = match entry {
                Entry::FindMatch => {
                    link("FIND MATCH");
                    continue;
                }
                Entry::CreateMatch => {
                    link("CREATE NEW MATCH");
                    continue;
                }
                Entry::SpecifyServer => {
                    link("SPECIFY SERVER");
                    continue;
                }
                Entry::Paste => {
                    link("PASTE SERVER ADDRESS");
                    continue;
                }
                Entry::SelectLevel => {
                    link("SELECT LEVEL");
                    continue;
                }
                Entry::CoopSettings => {
                    link("COOPERATIVE SETTINGS");
                    continue;
                }
                Entry::ItemSettings => {
                    link("COOPERATIVE ITEM SETTINGS");
                    continue;
                }
                Entry::Rule(i) => (self.rules[i].label, self.rules[i].text()),
                Entry::Name => ("PLAYER NAME", self.name.clone()),
                Entry::Character => {
                    let name = self.characters.get(usize::from(self.character));
                    ("CHARACTER", name.cloned().unwrap_or_default())
                }
                Entry::Port => ("PORT (UDP)", self.port.to_string()),
                Entry::Password if self.password.is_empty() => ("PASSWORD", "NONE".to_owned()),
                Entry::Password => ("PASSWORD", self.password.clone()),
                Entry::MaxPlayers => ("MAX PLAYERS", self.max_players.to_string()),
                Entry::Difficulty => {
                    let name = DIFFICULTIES[usize::from(self.difficulty)];
                    ("DIFFICULTY", name.to_owned())
                }
            };
            let range = self.range(entry);
            view.rows.push(SettingView {
                rect,
                label,
                value,
                can_decrease: range.is_some_and(|(value, least, _)| value > least),
                can_increase: range.is_some_and(|(value, _, most)| value < most),
                focused,
            });
        }
        let row = |i: usize, label: &str, right: String| {
            self.rect_of(i).map(|rect| RowView {
                rect,
                label: label.to_owned(),
                right,
                focused: i == self.focus,
            })
        };
        match self.page {
            Page::Hub | Page::Rules | Page::ItemRules => {}
            Page::Hosts => {
                view.list = self
                    .games
                    .iter()
                    .enumerate()
                    .filter_map(|(i, g)| row(i, &g.name, self.game_line(g)))
                    .collect();
                if self.games.is_empty() {
                    view.hints_y = 200.0;
                    view.hints
                        .push("Looking for games on your network...".to_owned());
                }
                for (side, label) in Side::ALL
                    .into_iter()
                    .zip(["F2 specify IP", "INS create match"])
                {
                    view.actions.push(LinkView {
                        rect: side.rect(),
                        label: label.to_owned(),
                        focused: false,
                        lift: 0.0,
                    });
                }
            }
            Page::Characters => {
                view.list = (self.characters.iter().enumerate())
                    .filter_map(|(i, name)| row(i, name, String::new()))
                    .collect();
            }
            Page::Session => {
                view.hints_y = 366.0;
                view.hints
                    .push(coop_addr::join_line(&self.own_addresses, self.port));
                view.hints.push(coop_addr::internet_note(self.port));
            }
            Page::Levels => {
                view.list = self
                    .levels
                    .iter()
                    .enumerate()
                    .filter_map(|(i, l)| {
                        let label = if l.label.is_empty() { &l.id } else { &l.label };
                        row(i, label, level_number(&l.id))
                    })
                    .collect();
            }
        }
        view.more_above = self.scroll > 0;
        view.more_below = self.count() - self.scroll.min(self.count()) > self.visible();
        view
    }

    /// The small text of one found game: its level, players and what is wrong with its build.
    fn game_line(&self, game: &FoundGame) -> String {
        let mark = match game.build {
            Build::Same if game.locked => "   PASSWORD",
            Build::Same => "",
            Build::Older => "   OLDER VERSION",
            Build::Newer => "   NEWER VERSION",
            Build::Other => "   DIFFERENT VERSION",
            Build::OtherMods => "   OTHER MODS",
        };
        format!(
            "{}   {}/{}{mark}",
            self.level_label(&game.level),
            game.players,
            game.max_players
        )
    }

    /// Draw the page without the game's pictures and fonts.
    pub fn draw(&self, out: &mut DrawList) {
        fn text(out: &mut DrawList, x: f32, y: f32, s: &str, size: f32, align: TextAlign) {
            out.texts.push(TextRun {
                pos: Vec2 { x, y },
                text: Cow::Owned(s.to_owned()),
                size,
                color: theme::TEXT,
                align,
                wrap: None,
                spans: Vec::new(),
            });
        }
        fn boxed(out: &mut DrawList, r: Rect, label: &str, focused: bool) {
            let color = if focused { theme::FOCUSED } else { theme::IDLE };
            out.quads.push(Quad { rect: r, color });
            let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0 - 18.0);
            text(out, x, y, label, 28.0, TextAlign::Center);
        }
        let view = self.view();
        let middle = CANVAS_W / 2.0;
        // A popup takes the page's place: the list has no layers.
        if let Some(name) = &view.naming {
            text(
                out,
                middle,
                name.panel.y,
                name.title,
                40.0,
                TextAlign::Center,
            );
            let shown = crate::data_wizard::field_view(&name.text, name.cursor, true);
            boxed(out, name.field, &shown, false);
            boxed(out, name.ok, "OK", true);
            boxed(out, name.cancel, "CANCEL", false);
            return;
        }
        if let Some(notice) = &view.notice {
            for (i, line) in notice.lines.iter().enumerate() {
                let y = notice.panel.y + 40.0 * i as f32;
                text(out, middle, y, line, 30.0, TextAlign::Center);
            }
            boxed(out, notice.ok, "OK", true);
            return;
        }
        text(out, middle, 60.0, view.caption, 56.0, TextAlign::Center);
        for link in view.links.iter().chain(&view.actions) {
            boxed(out, link.rect, &link.label, link.focused);
        }
        for row in &view.rows {
            let label = format!("{}: {}", row.label, row.value);
            boxed(out, row.rect, &label, row.focused);
        }
        for row in &view.list {
            let label = format!("{}   {}", row.label, row.right);
            boxed(out, row.rect, &label, row.focused);
        }
        for (i, hint) in view.hints.iter().enumerate() {
            let y = (view.hints_y + 18.0 * i as f32) * SY;
            text(out, middle, y, hint, 26.0, TextAlign::Center);
        }
        boxed(out, back_rect(), "BACK", false);
    }
}

#[cfg(test)]
#[path = "coop_menu_tests.rs"]
mod tests;
