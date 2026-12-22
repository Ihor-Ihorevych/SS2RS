//! The co-op screen of the main menu (T08-044): host a game or join one, with the level, the port or address and the
//! player's name, starting what `--host` / `--connect` / `--name` start.
//!
//! One form, no lobby: **Mode** (Host or Join), **Level** (the host's pick; a joining player has no such row, the
//! host announces its level and the client loads it, T08-049), **Port** (host) or **Address** (join, `HOST[:PORT]`), **Name**, **Start** and **Back**. Up and Down
//! move, Left and Right change the mode and the level, the other rows are text fields. The screen knows nothing of the
//! network: it hands back a [`CoopRequest`].

use std::borrow::Cow;

use ss2_core::input::NavInput;

use crate::coop_addr;

use crate::data_wizard::{TextField, WizardInput};
use crate::draw::{Color, DrawList, Quad, TextAlign, TextRun};
use crate::geometry::{CANVAS_W, Rect, Vec2};
use crate::level_select::PickerEntry;
use crate::menu::UiInput;
use crate::theme;

/// The port `--host` listens on when none is given.
pub const DEFAULT_PORT: u16 = 25600;
/// The longest player name, in characters.
pub const MAX_NAME_CHARS: usize = 16;
/// The longest address, in characters.
pub const MAX_ADDRESS_CHARS: usize = 64;
/// The most games of the network search the Join form lists.
pub const MAX_LISTED_GAMES: usize = 4;

const BAD: Color = Color([1.0, 0.45, 0.40, 1.0]);
const DIM: Color = Color([0.75, 0.77, 0.82, 1.0]);
const ROW_X: f32 = 360.0;
const ROW_W: f32 = 1200.0;
const ROW_H: f32 = 72.0;
const ROW_STEP: f32 = 86.0;
const TOP: f32 = 200.0;
/// Where the found games start, and their row height and step.
const GAMES_TOP: f32 = 840.0;
const GAME_H: f32 = 44.0;
const GAME_STEP: f32 = 50.0;

/// What the player chose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoopRequest {
    /// Host (true) or join (false).
    pub host: bool,
    /// The level id both sides play.
    pub level: String,
    /// The port to listen on (host).
    pub port: u16,
    /// The host to join, as typed (join); the app adds the default port.
    pub address: String,
    /// The player's name.
    pub name: String,
}

/// A game the network search found (T08-019b), listed on the Join form.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    Mode,
    Level,
    Port,
    Address,
    /// T08-086: a button that puts the clipboard into the address (a touch screen has no Ctrl+V).
    Paste,
    Name,
    Start,
    Back,
    /// A found game, by its place in the list.
    Game(usize),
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

/// The co-op screen. See the module documentation.
#[derive(Clone, Debug)]
pub struct CoopMenu {
    levels: Vec<PickerEntry>,
    level: usize,
    host: bool,
    port: TextField,
    address: TextField,
    name: TextField,
    focus: Row,
    pressed: Option<Row>,
    problem: Option<String>,
    /// The LAN addresses of this machine, for the host form (T08-062).
    own_addresses: Vec<std::net::Ipv4Addr>,
    /// The games on the network, for the join form (T08-019b).
    games: Vec<FoundGame>,
    /// Whether the join form has the paste button.
    paste_button: bool,
    /// Seconds the screen has been up (the cursor blinks).
    time: f32,
}

impl CoopMenu {
    /// The port the Host form starts with (the options screen's host port).
    pub fn set_port(&mut self, port: u16) {
        self.port.set(&port.to_string());
    }

    /// A screen offering `levels`, starting on `default_level` when it is one of them.
    pub fn new(levels: Vec<PickerEntry>, default_level: &str, name: &str) -> Self {
        let level = levels
            .iter()
            .position(|l| l.id.eq_ignore_ascii_case(default_level))
            .unwrap_or(0);
        let mut port = TextField::new(5);
        port.set(&DEFAULT_PORT.to_string());
        let mut field = TextField::new(MAX_NAME_CHARS);
        field.set(name);
        Self {
            levels,
            level,
            host: true,
            port,
            address: TextField::new(MAX_ADDRESS_CHARS),
            name: field,
            focus: Row::Mode,
            pressed: None,
            problem: None,
            own_addresses: Vec::new(),
            games: Vec::new(),
            paste_button: false,
            time: 0.0,
        }
    }

    /// The addresses of this machine that others can join (already filtered, see [`coop_addr::usable_lan`]); the host form
    /// shows them with the port.
    pub fn set_own_addresses(&mut self, addrs: Vec<std::net::Ipv4Addr>) {
        self.own_addresses = addrs;
    }

    /// Whether the Join form is shown (the app searches the network then).
    pub fn joining(&self) -> bool {
        !self.host
    }

    /// Replaces the list of found games. The focus stays on the same game when it is still there.
    pub fn set_found_games(&mut self, games: Vec<FoundGame>) {
        let old = std::mem::replace(&mut self.games, games);
        let shown = &self.games[..self.listed()];
        let follow = |row: Row| match row {
            Row::Game(i) => old
                .get(i)
                .and_then(|g| shown.iter().position(|n| n.address == g.address))
                .map(Row::Game),
            other => Some(other),
        };
        let focus = follow(self.focus).unwrap_or(Row::Address);
        let pressed = self.pressed.and_then(follow);
        self.focus = focus;
        self.pressed = pressed;
    }

    fn listed(&self) -> usize {
        self.games.len().min(MAX_LISTED_GAMES)
    }

    /// The level as the player knows it, or the id when this build does not list it.
    fn level_label<'a>(&'a self, id: &'a str) -> &'a str {
        self.levels
            .iter()
            .find(|l| l.id.eq_ignore_ascii_case(id) && !l.label.is_empty())
            .map_or(id, |l| &l.label)
    }

    /// The line of one found game.
    fn game_line(&self, game: &FoundGame) -> String {
        let mark = match game.build {
            Build::Same => "",
            Build::Older => "   OLDER VERSION",
            Build::Newer => "   NEWER VERSION",
            Build::Other => "   DIFFERENT VERSION",
        };
        format!(
            "{}   {}   {}/{}{mark}",
            game.name,
            self.level_label(&game.level),
            game.players,
            game.max_players
        )
    }

    /// The last address typed in an earlier run (T08-062), put in the join field.
    pub fn set_remembered_address(&mut self, address: &str) {
        self.address.set(address);
    }

    /// Shows a paste button on the join form (T08-086, for a machine without a keyboard).
    pub fn set_paste_button(&mut self, on: bool) {
        self.paste_button = on;
    }

    /// The clipboard's text for the address field ([`CoopMenuCommand::Paste`]), in place of what is there.
    pub fn paste_address(&mut self, text: Option<&str>) {
        match text.map(str::trim).filter(|t| !t.is_empty()) {
            Some(text) => {
                self.address.set(text);
                self.problem = coop_addr::parse_address(self.address.text(), DEFAULT_PORT)
                    .err()
                    .map(|e| e.text().to_owned());
            }
            None => self.problem = Some("There is no text on the clipboard".to_owned()),
        }
    }

    /// Opens the screen in join mode with a sentence on top: why the last connection failed.
    pub fn show_join_problem(&mut self, text: String) {
        self.host = false;
        self.focus = Row::Address;
        self.problem = Some(text);
    }

    /// Seconds since the screen opened; the app passes the menu clock each frame (the cursor blinks).
    pub fn set_time(&mut self, seconds: f32) {
        self.time = seconds;
    }

    /// Whether the focus is on a text field (the keyboard types then).
    pub fn typing(&self) -> bool {
        matches!(self.focus, Row::Port | Row::Address | Row::Name)
    }

    fn rows(&self) -> Vec<Row> {
        // T08-049: a joining player does not pick the level, the host's is loaded.
        if self.host {
            vec![
                Row::Mode,
                Row::Level,
                Row::Port,
                Row::Name,
                Row::Start,
                Row::Back,
            ]
        } else {
            let mut rows = vec![Row::Mode, Row::Address];
            if self.paste_button {
                rows.push(Row::Paste);
            }
            rows.extend([Row::Name, Row::Start, Row::Back]);
            rows.extend((0..self.listed()).map(Row::Game));
            rows
        }
    }

    fn rect_of(index: usize, row: Row) -> Rect {
        if let Row::Game(i) = row {
            return Rect {
                x: ROW_X,
                y: GAMES_TOP + GAME_STEP * i as f32,
                w: ROW_W,
                h: GAME_H,
            };
        }
        Rect {
            x: ROW_X,
            y: TOP + ROW_STEP * index as f32,
            w: ROW_W,
            h: ROW_H,
        }
    }

    fn row_at(&self, p: Vec2) -> Option<Row> {
        self.rows()
            .into_iter()
            .enumerate()
            .find(|(i, r)| Self::rect_of(*i, *r).contains(p))
            .map(|(_, r)| r)
    }

    fn field_mut(&mut self) -> Option<&mut TextField> {
        match self.focus {
            Row::Port => Some(&mut self.port),
            Row::Address => Some(&mut self.address),
            Row::Name => Some(&mut self.name),
            _ => None,
        }
    }

    fn step_row(&mut self, delta: isize) {
        let rows = self.rows();
        let at = rows.iter().position(|r| *r == self.focus).unwrap_or(0);
        let next = (at as isize + delta).rem_euclid(rows.len() as isize) as usize;
        self.focus = rows[next];
    }

    fn change(&mut self, delta: isize) {
        match self.focus {
            Row::Mode => self.host = !self.host,
            Row::Level if !self.levels.is_empty() => {
                let n = self.levels.len() as isize;
                self.level = (self.level as isize + delta).rem_euclid(n) as usize;
            }
            _ => {}
        }
    }

    /// What Start would send, or what is wrong.
    ///
    /// # Errors
    /// A sentence about the first bad field.
    pub fn request(&self) -> Result<CoopRequest, &'static str> {
        let Some(level) = self.levels.get(self.level) else {
            return Err("There are no levels to play");
        };
        let name = self.name.text().trim();
        if name.is_empty() {
            return Err("Type a name");
        }
        let port = if self.host {
            parse_port(self.port.text())?
        } else {
            DEFAULT_PORT
        };
        let address = self.address.text().trim().to_owned();
        if !self.host {
            coop_addr::parse_address(&address, DEFAULT_PORT)
                .map_err(coop_addr::AddressError::text)?;
        }
        Ok(CoopRequest {
            host: self.host,
            level: level.id.clone(),
            port,
            address,
            name: name.to_owned(),
        })
    }

    fn activate(&mut self) -> Option<CoopMenuCommand> {
        match self.focus {
            Row::Start => match self.request() {
                Ok(request) => {
                    self.problem = None;
                    Some(CoopMenuCommand::Start(request))
                }
                Err(problem) => {
                    self.problem = Some(problem.to_owned());
                    None
                }
            },
            Row::Back => Some(CoopMenuCommand::Back),
            Row::Paste => Some(CoopMenuCommand::Paste),
            Row::Game(i) => self.join_game(i),
            Row::Mode | Row::Level => {
                self.change(1);
                None
            }
            // T08-062: Enter in a text field connects (or starts) when the form is complete.
            Row::Port | Row::Address | Row::Name => match self.request() {
                Ok(request) => {
                    self.problem = None;
                    Some(CoopMenuCommand::Start(request))
                }
                Err(problem) => {
                    self.problem = Some(problem.to_owned());
                    None
                }
            },
        }
    }

    /// Fills in the address of a found game and joins it.
    fn join_game(&mut self, index: usize) -> Option<CoopMenuCommand> {
        let game = self.games.get(index)?;
        let fix = match game.build {
            Build::Same => None,
            Build::Older => Some("an older build. The host needs to update"),
            Build::Newer => Some("a newer build. Update this game"),
            Build::Other => Some("another build. Use the same one"),
        };
        if let Some(fix) = fix {
            self.problem = Some(format!("Different version: {} runs {fix}", game.name));
            return None;
        }
        self.address.set(&game.address);
        match self.request() {
            Ok(request) => {
                self.problem = None;
                Some(CoopMenuCommand::Start(request))
            }
            Err(problem) => {
                self.problem = Some(problem.to_owned());
                None
            }
        }
    }

    /// React to one input.
    pub fn handle(&mut self, input: WizardInput) -> Option<CoopMenuCommand> {
        match input {
            WizardInput::Text(text) => {
                let port = self.focus == Row::Port;
                if let Some(field) = self.field_mut() {
                    if port {
                        let digits: String = text.chars().filter(char::is_ascii_digit).collect();
                        field.insert_str(&digits);
                    } else {
                        field.insert_str(&text);
                    }
                }
            }
            WizardInput::Backspace => {
                if let Some(f) = self.field_mut() {
                    f.backspace();
                }
            }
            WizardInput::Delete => {
                if let Some(f) = self.field_mut() {
                    f.delete();
                }
            }
            WizardInput::Home => {
                if let Some(f) = self.field_mut() {
                    f.home();
                }
            }
            WizardInput::End => {
                if let Some(f) = self.field_mut() {
                    f.end();
                }
            }
            WizardInput::Ui(UiInput::Nav(nav)) => return self.nav(nav),
            WizardInput::Ui(UiInput::PointerMoved(_)) => {}
            WizardInput::Ui(UiInput::PointerPressed(p)) => self.pressed = self.row_at(p),
            WizardInput::Ui(UiInput::PointerReleased(p)) => {
                let pressed = self.pressed.take();
                if pressed.is_some() && pressed == self.row_at(p) {
                    self.focus = pressed.unwrap_or(Row::Mode);
                    if !self.typing() {
                        return self.activate();
                    }
                }
            }
        }
        None
    }

    fn nav(&mut self, nav: NavInput) -> Option<CoopMenuCommand> {
        match nav {
            NavInput::Up => self.step_row(-1),
            NavInput::Down => self.step_row(1),
            NavInput::Left => match self.focus {
                Row::Mode | Row::Level => self.change(-1),
                _ => {
                    if let Some(f) = self.field_mut() {
                        f.left();
                    }
                }
            },
            NavInput::Right => match self.focus {
                Row::Mode | Row::Level => self.change(1),
                _ => {
                    if let Some(f) = self.field_mut() {
                        f.right();
                    }
                }
            },
            NavInput::Activate => return self.activate(),
            NavInput::Back => return Some(CoopMenuCommand::Back),
        }
        None
    }

    /// The rows as drawn: label, value, whether focused.
    pub fn lines(&self) -> Vec<(&'static str, String, bool)> {
        let blink = ((self.time * 2.0) as u32).is_multiple_of(2);
        let field = |f: &TextField, on: bool| {
            if on {
                let mut s: String = f.text().chars().take(f.cursor()).collect();
                s.push(if blink { '|' } else { ' ' });
                s.extend(f.text().chars().skip(f.cursor()));
                s
            } else {
                f.text().to_owned()
            }
        };
        self.rows()
            .into_iter()
            .map(|row| {
                let on = row == self.focus;
                let (label, value) = match row {
                    Row::Mode => (
                        "Mode",
                        if self.host {
                            "< Host a game >"
                        } else {
                            "< Join a game >"
                        }
                        .to_owned(),
                    ),
                    Row::Level => {
                        let name = self
                            .levels
                            .get(self.level)
                            .map_or("-", |l| if l.label.is_empty() { &l.id } else { &l.label });
                        ("Level", format!("< {name} >"))
                    }
                    Row::Port => ("Port (UDP)", field(&self.port, on)),
                    Row::Address => ("Host address", field(&self.address, on)),
                    Row::Paste => ("", "PASTE ADDRESS".to_owned()),
                    Row::Name => ("Your name", field(&self.name, on)),
                    Row::Start => (
                        "",
                        if self.host { "START HOSTING" } else { "JOIN" }.to_owned(),
                    ),
                    Row::Back => ("", "BACK".to_owned()),
                    Row::Game(i) => (
                        "",
                        self.games
                            .get(i)
                            .map_or_else(String::new, |g| self.game_line(g)),
                    ),
                };
                (label, value, on)
            })
            .collect()
    }

    /// Draw the screen.
    pub fn draw(&self, out: &mut DrawList) {
        let text = |out: &mut DrawList, x: f32, y: f32, s: String, size: f32, color, align| {
            out.texts.push(TextRun {
                pos: Vec2 { x, y },
                text: Cow::Owned(s),
                size,
                color,
                align,
            });
        };
        text(
            out,
            CANVAS_W / 2.0,
            60.0,
            if self.host {
                "Co-op: host a game"
            } else {
                "Co-op: join a game"
            }
            .to_owned(),
            56.0,
            theme::TEXT,
            TextAlign::Center,
        );
        let rows = self.rows();
        for (i, (row, (label, value, focused))) in rows.into_iter().zip(self.lines()).enumerate() {
            let rect = Self::rect_of(i, row);
            let (size, drop) = match row {
                Row::Game(_) => (28.0, 6.0),
                _ => (34.0, 16.0),
            };
            out.quads.push(Quad {
                rect,
                color: if focused { theme::FOCUSED } else { theme::IDLE },
            });
            if label.is_empty() {
                text(
                    out,
                    rect.x + rect.w / 2.0,
                    rect.y + drop,
                    value,
                    size,
                    theme::TEXT,
                    TextAlign::Center,
                );
            } else {
                text(
                    out,
                    rect.x + 20.0,
                    rect.y + 18.0,
                    label.to_owned(),
                    30.0,
                    theme::TEXT,
                    TextAlign::Left,
                );
                text(
                    out,
                    rect.x + rect.w - 20.0,
                    rect.y + 18.0,
                    value,
                    30.0,
                    theme::TEXT,
                    TextAlign::Right,
                );
            }
        }
        let y = TOP + ROW_STEP * 6.0;
        let line = |out: &mut DrawList, n: f32, s: String, color| {
            text(
                out,
                CANVAS_W / 2.0,
                y + 38.0 * n,
                s,
                26.0,
                color,
                TextAlign::Center,
            );
        };
        if let Some(problem) = &self.problem {
            line(out, 0.0, problem.clone(), BAD);
        } else if self.host {
            let port = parse_port(self.port.text()).unwrap_or(DEFAULT_PORT);
            line(
                out,
                0.0,
                coop_addr::join_line(&self.own_addresses, port),
                DIM,
            );
            line(out, 1.0, coop_addr::internet_note(port), DIM);
        } else {
            line(
                out,
                0.0,
                "Type or paste (Ctrl+V) the host's address. Enter connects, Esc goes back"
                    .to_owned(),
                DIM,
            );
            line(out, 1.0, "The host chooses the level".to_owned(), DIM);
        }
        if !self.host {
            let title = match self.games.len() {
                0 => "Looking for games on your network...".to_owned(),
                n if n > MAX_LISTED_GAMES => {
                    format!("Games on your network (first {MAX_LISTED_GAMES} of {n})")
                }
                _ => "Games on your network".to_owned(),
            };
            text(
                out,
                CANVAS_W / 2.0,
                GAMES_TOP - 40.0,
                title,
                26.0,
                theme::TEXT,
                TextAlign::Center,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu() -> CoopMenu {
        CoopMenu::new(
            vec![
                PickerEntry::new("1_1_jungle", "1", "Jungle"),
                PickerEntry::new("1_2_ApproachingVillage", "1", "Village"),
            ],
            "1_2_approachingvillage",
            "Sam",
        )
    }

    fn nav(m: &mut CoopMenu, n: NavInput) -> Option<CoopMenuCommand> {
        m.handle(WizardInput::Ui(UiInput::Nav(n)))
    }

    #[test]
    fn host_request_has_the_defaults() {
        let m = menu();
        let r = m.request().unwrap();
        assert!(r.host);
        assert_eq!(r.port, 25600);
        assert_eq!(r.level, "1_2_ApproachingVillage");
        assert_eq!(r.name, "Sam");
    }

    #[test]
    fn join_needs_an_address_and_port_takes_digits_only() {
        let mut m = menu();
        nav(&mut m, NavInput::Right); // Join
        assert_eq!(
            m.request(),
            Err("Type the host's address, like 192.168.1.20:25600")
        );
        m.set_remembered_address("bad:port");
        assert!(m.request().is_err());
        m.set_remembered_address("");
        nav(&mut m, NavInput::Down); // address (a joining player does not pick the level)
        assert!(m.typing());
        m.handle(WizardInput::Text("10.0.0.5:25601".into()));
        let r = m.request().unwrap();
        assert!(!r.host);
        assert_eq!(r.address, "10.0.0.5:25601");
        // back to host: the port field filters letters.
        nav(&mut m, NavInput::Up);
        nav(&mut m, NavInput::Left);
        nav(&mut m, NavInput::Down);
        nav(&mut m, NavInput::Down);
        m.handle(WizardInput::End);
        m.handle(WizardInput::Backspace);
        m.handle(WizardInput::Text("x7".into()));
        assert_eq!(m.port.text(), "25607");
        assert_eq!(m.request().unwrap().port, 25607);
    }

    #[test]
    fn start_returns_the_request_and_escape_goes_back() {
        let mut m = menu();
        for _ in 0..4 {
            nav(&mut m, NavInput::Down);
        }
        assert!(matches!(
            nav(&mut m, NavInput::Activate),
            Some(CoopMenuCommand::Start(_))
        ));
        assert_eq!(nav(&mut m, NavInput::Back), Some(CoopMenuCommand::Back));
    }

    #[test]
    fn a_found_game_is_listed_and_selecting_it_joins() {
        let game = |address: &str, build| FoundGame {
            address: address.into(),
            name: "Ann".into(),
            level: "1_1_jungle".into(),
            players: 1,
            max_players: 4,
            build,
        };
        let mut m = menu();
        nav(&mut m, NavInput::Right); // Join
        assert!(m.joining());
        m.set_found_games(vec![game("10.0.0.2:25600", Build::Other)]);
        nav(&mut m, NavInput::Up); // wraps to the last game
        assert_eq!(
            m.lines().last().unwrap().1,
            "Ann   Jungle   1/4   DIFFERENT VERSION"
        );
        assert_eq!(nav(&mut m, NavInput::Activate), None, "another build");
        // The focus follows the game when the list changes.
        m.set_found_games(vec![
            game("10.0.0.1:25600", Build::Same),
            game("10.0.0.2:25600", Build::Same),
        ]);
        assert!(matches!(
            nav(&mut m, NavInput::Activate),
            Some(CoopMenuCommand::Start(r)) if !r.host && r.address == "10.0.0.2:25600"
        ));
        m.set_found_games(Vec::new());
        assert!(m.typing(), "the game is gone: back on the address field");
        // Every row and every listed game stays on the screen.
        m.set_found_games(vec![game("10.0.0.3:1", Build::Same); 9]);
        assert_eq!(m.lines().len(), 5 + MAX_LISTED_GAMES);
        let last = CoopMenu::rect_of(8, Row::Game(MAX_LISTED_GAMES - 1));
        assert!(last.y + last.h <= crate::geometry::CANVAS_H);
    }

    #[test]
    fn the_paste_button_fills_in_the_address() {
        let mut m = menu();
        m.set_remembered_address("10.0.0.5");
        nav(&mut m, NavInput::Right); // join
        assert!(!m.rows().contains(&Row::Paste), "only when asked for");
        m.set_paste_button(true);
        nav(&mut m, NavInput::Down);
        nav(&mut m, NavInput::Down);
        assert!(!m.typing());
        assert_eq!(
            nav(&mut m, NavInput::Activate),
            Some(CoopMenuCommand::Paste)
        );
        m.paste_address(None);
        assert!(m.problem.is_some());
        m.paste_address(Some("tcp://0.tcp.eu.ngrok.io:12345\n"));
        assert_eq!(m.problem, None);
        assert_eq!(
            m.request().unwrap().address,
            "tcp://0.tcp.eu.ngrok.io:12345"
        );
        m.paste_address(Some("some other text"));
        assert!(m.problem.is_some());
    }

    #[test]
    fn port_parsing() {
        assert_eq!(parse_port("25600"), Ok(25600));
        assert!(parse_port("0").is_err());
        assert!(parse_port("70000").is_err());
        assert!(parse_port("").is_err());
    }

    #[test]
    fn level_row_cycles() {
        let mut m = menu();
        nav(&mut m, NavInput::Down);
        nav(&mut m, NavInput::Right);
        assert_eq!(m.request().unwrap().level, "1_1_jungle");
    }

    #[test]
    fn enter_in_a_field_connects_and_a_problem_is_shown() {
        let mut m = menu();
        nav(&mut m, NavInput::Right); // Join
        nav(&mut m, NavInput::Down); // address, empty
        assert_eq!(nav(&mut m, NavInput::Activate), None);
        assert!(
            m.problem
                .as_deref()
                .is_some_and(|p| p.starts_with("Type the host"))
        );
        m.handle(WizardInput::Text("10.0.0.5".into()));
        assert!(matches!(
            nav(&mut m, NavInput::Activate),
            Some(CoopMenuCommand::Start(r)) if r.address == "10.0.0.5"
        ));
        m.show_join_problem("Refused: the server is full".into());
        assert!(!m.host);
        assert!(m.typing());
    }

    #[test]
    fn the_cursor_blinks_and_the_host_form_names_the_addresses() {
        let mut m = menu();
        nav(&mut m, NavInput::Right);
        nav(&mut m, NavInput::Down);
        m.set_time(0.0);
        assert!(m.lines()[1].1.contains('|'));
        m.set_time(0.6);
        assert!(!m.lines()[1].1.contains('|'));
        nav(&mut m, NavInput::Up);
        nav(&mut m, NavInput::Left);
        m.set_own_addresses(vec![std::net::Ipv4Addr::new(192, 168, 1, 20)]);
        let mut list = DrawList::default();
        m.draw(&mut list);
        assert!(
            list.texts
                .iter()
                .any(|t| t.text.contains("192.168.1.20:25600"))
        );
        assert!(
            list.texts
                .iter()
                .any(|t| t.text.contains("forward UDP port 25600"))
        );
    }
}
