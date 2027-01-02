//! The multiplayer screens of the main menu (T08-044, T10-150): "MULTIPLAYER" opens `ss2_ui::coop_menu`, and its Start begins a hosted or joined
//! game exactly as `--host` / `--connect` do, without restarting the process.

use ss2_game::difficulty::Difficulty;
use ss2_platform_api::{InputEvent, KeyCode};
use ss2_ui::UiInput;
use ss2_ui::coop_menu::{CoopMenu, CoopMenuCommand, CoopRequest};
use ss2_ui::data_wizard::WizardInput;

use super::App;
use crate::coop_lan::CoopPrefs;
use crate::coop_runtime::{CoopArgs, CoopRole};
use crate::play::TEST_ROOM_ID;
use crate::scoreboard::Row;
use ss2_ui::slot_screen::{SlotEntry, SlotMode, SlotScreen};

/// The level the screen offers first.
const DEFAULT_LEVEL: &str = "1_1_jungle";

/// The launch arguments a co-op request stands for.
pub(crate) fn args_of(request: &CoopRequest) -> CoopArgs {
    let role = if request.host {
        CoopRole::Host { port: request.port }
    } else {
        CoopRole::Client {
            addr: crate::coop_runtime::with_default_port(&request.address),
        }
    };
    CoopArgs {
        role,
        name: request.name.clone(),
        dedicated: false,
        max_players: None,
        password: request.password.clone(),
    }
}

/// T08-062: what the co-op screen remembers and the join it started.
pub(super) struct CoopUx {
    /// `coop.toml` beside the settings file.
    path: Option<std::path::PathBuf>,
    pub(super) prefs: CoopPrefs,
    /// The connection in progress was started from the Join form (a failure returns to it).
    pub(super) joined: bool,
    /// T08-019b: the LAN search of the Join form.
    search: Option<crate::coop_discovery::LanSearch>,
    /// T09-009: the choices behind the rows of the character setting.
    pub(super) looks: Vec<String>,
    /// T09-783: the one with the focus while it is being chosen.
    pub(super) page: crate::character_page::CharacterPage,
    /// T08-090: the passwords typed in this run, of the game hosted and of the one joined (they are not written down).
    host_password: String,
    join_password: String,
}

impl CoopUx {
    /// Loads the remembered address and name that sit beside the settings file.
    pub(super) fn load(settings_path: Option<&std::path::Path>) -> Self {
        let path = settings_path
            .and_then(std::path::Path::parent)
            .map(|dir| dir.join("coop.toml"));
        let prefs = path.as_deref().map(CoopPrefs::load).unwrap_or_default();
        let prefs = prefs.named();
        Self {
            path,
            prefs,
            joined: false,
            search: None,
            looks: Vec::new(),
            page: Default::default(),
            host_password: String::new(),
            join_password: String::new(),
        }
    }

    /// Another profile is in use (T10-222): what its `coop.toml` holds is in force, and what changes from now on goes there.
    pub(super) fn turn_to(&mut self, settings_path: &std::path::Path) {
        let Self { path, prefs, .. } = Self::load(Some(settings_path));
        (self.path, self.prefs) = (path, prefs);
    }

    /// The character at `index` of the list is the chosen one from now on. Without a list (no game data) the choice of an
    /// earlier run stays. So does one that is not there now (T10-225: of a mod that is off, or of another game folder) while
    /// Sam is chosen, who stands first in the list and in its place, so that it is there again when the mod is.
    pub(super) fn keep_character(&mut self, index: usize) {
        let Some(look) = self.looks.get(index) else {
            return;
        };
        let away = (self.prefs.character.as_ref()).is_some_and(|mine| !self.looks.contains(mine));
        if !look.is_empty() {
            self.prefs.character = Some(look.clone());
        } else if !away {
            self.prefs.character = None;
        }
    }

    /// Write `coop.toml` again after the options screen changed a value of it.
    pub(super) fn save_prefs(&self) {
        if let Some(path) = &self.path {
            self.prefs.save(path);
        }
    }
}

/// The rows of the scoreboard and of the `players` command (T08-062): one per seat, with the ping and loss this machine knows.
pub(super) fn rows_of(
    coop: &crate::coop_app::CoopApp,
    session: &ss2_game::play::PlaySession,
) -> Vec<Row> {
    let local = session.local_player();
    session
        .seated()
        .into_iter()
        .filter_map(|slot| {
            let info = session.player_info(slot)?;
            let (ping_us, loss_permille) = coop.link_of(slot, local);
            Some(Row {
                slot: slot.0,
                name: session.player_name(slot)?.to_owned(),
                alive: info.alive,
                // T08-055: every row's kills (a client's from the snapshot).
                kills: session.player_stats(slot).map(|st| st.kills),
                deaths: info.deaths,
                ping_us,
                loss_permille,
                local: slot == local,
            })
        })
        .collect()
}

/// What the page says on a server (T08-177).
const VOTE_NOTE: &str =
    "On this server the players decide together: more than half of the others have to agree.";

/// "SELECT LEVEL" of a server whose players may vote for one (T10-151): the levels of this install. One the server has not is
/// answered in the chat.
pub(crate) fn level_vote(levels: &crate::play::Levels) -> SlotScreen {
    let all = levels.shown_entries().into_iter();
    let entries = all
        .filter(|e| e.id != TEST_ROOM_ID)
        .map(|e| SlotEntry::new(&e.id, &e.label, &e.id, &e.label))
        .collect();
    let mut screen = SlotScreen::new(SlotMode::Levels, entries);
    screen.set_note(Some(LEVEL_NOTE.to_owned()));
    screen
}

/// What that page says below the list.
const LEVEL_NOTE: &str =
    "On this server the players choose the level: more than half of them have to agree.";

/// The list of the host's "PLAYERS" page: everybody but himself, the seat and the name together as the entry's key, so
/// that another player who takes the seat is not taken for the one before.
fn player_entries(rows: &[Row]) -> Vec<SlotEntry> {
    let others = rows.iter().filter(|r| !r.local);
    others
        .map(|r| {
            let mut entry = SlotEntry::new(&format!("{}:{}", r.slot, r.name), &r.name, "", "");
            entry.age = crate::scoreboard::cells(r)[3].clone();
            entry
        })
        .collect()
}

impl App {
    /// "MULTIPLAYER" of the main menu: show the screen.
    pub(super) fn open_coop_menu(&mut self) {
        let name = self
            .coop_name
            .clone()
            .or_else(|| self.coop_ux.prefs.name.clone())
            .unwrap_or_else(crate::coop_lan::first_name);
        let mut screen = CoopMenu::new(self.levels.shown_entries(), DEFAULT_LEVEL, &name);
        screen.set_port(self.coop_ux.prefs.host_port());
        screen.set_max_players(
            self.coop_ux.prefs.host_max_players(),
            crate::coop_lan::PLAYER_LIMITS,
        );
        let difficulty = self.game.gameplay.difficulty;
        if let Some(at) = Difficulty::ALL.iter().position(|d| *d == difficulty) {
            screen.set_difficulty(at as u8);
        }
        screen.set_rules(crate::coop_setup::offered(&self.game.rules));
        screen.set_own_addresses(crate::coop_lan::lan_addresses());
        if let Some(address) = &self.coop_ux.prefs.address {
            screen.set_remembered_address(address);
        }
        let looks = self.levels.vfs().map(ss2_game::player_look::all);
        let looks = looks.unwrap_or_default();
        let mine = self.coop_ux.prefs.character.as_deref().unwrap_or_default();
        let chosen = looks.iter().position(|l| l.id == mine).unwrap_or(0);
        screen.set_characters(
            looks.iter().map(|l| self.levels.said(&l.name)).collect(),
            chosen,
        );
        self.coop_ux.looks = looks.into_iter().map(|l| l.id).collect();
        screen.set_password(&self.coop_ux.host_password);
        screen.set_paste_button(cfg!(target_os = "android"));
        self.coop_screen = Some(screen);
        self.coop_ux.search = None;
    }

    /// T09-783: the character with the focus stands beside the list.
    pub(super) fn show_character(&mut self) {
        let index = self.coop_screen.as_ref().and_then(|s| s.shown_character());
        let id = index.and_then(|i| self.coop_ux.looks.get(i));
        if let Some(renderer) = &mut self.renderer {
            (self.coop_ux.page).set(renderer, &self.levels, id.map(String::as_str));
        }
    }

    /// T08-019b: while the Join form is up, looks for games on the network and lists them on it.
    pub(super) fn poll_lan_games(&mut self) {
        let Some(screen) = &mut self.coop_screen else {
            return;
        };
        if screen.joining() {
            let search = self.coop_ux.search.get_or_insert_default();
            screen.set_found_games(search.poll());
        } else {
            self.coop_ux.search = None;
        }
    }

    /// T08-062: the Join form again, with why the last try failed in words.
    pub(super) fn reopen_coop_join(&mut self, raw_reason: &str) {
        self.coop_ux.joined = false;
        self.open_coop_menu();
        if let Some(screen) = &mut self.coop_screen {
            // T08-145: the lockout after too many wrong passwords says "wrong passwords" too: it is not asked again.
            if ss2_ui::coop_addr::is_wrong_password(raw_reason) {
                screen.ask_join_password(&self.coop_ux.join_password);
            } else {
                screen.show_join_problem(&ss2_ui::coop_addr::explain_end_with_mods(
                    raw_reason,
                    &crate::coop_net::mod_names(),
                ));
            }
        }
    }

    /// T08-062: the connection that came from the Join form ended or could not start: back to the form with the reason. `false`
    /// when it did not come from there.
    pub(super) fn join_ended(&mut self, raw_reason: &str) -> bool {
        if !self.coop_ux.joined {
            return false;
        }
        // T08-145: a player who gave the join up (Cancel, Back) is back on the Join form with the address typed, and no complaint.
        if raw_reason == super::LEFT_COOP {
            self.coop_ux.joined = false;
            self.open_coop_menu();
            if let Some(screen) = &mut self.coop_screen {
                screen.show_join_form();
            }
            return true;
        }
        self.reopen_coop_join(raw_reason);
        true
    }

    /// The console command `players`: the seats with name, ping, kills and whether alive.
    pub(super) fn print_players(&mut self) {
        use ss2_ui::devconsole::LineKind;
        let lines = match (&self.coop, &self.phase) {
            (Some(coop), Some(super::Phase::Playing(p))) => {
                crate::scoreboard::player_lines(&rows_of(coop, &p.session))
            }
            _ => vec!["no co-op game is running".to_owned()],
        };
        for line in lines {
            self.dev.print(line, LineKind::Output);
        }
    }

    /// T10-018b: "PLAYERS" of the host's pause menu: who else is in the game. A guest of a server has it too (T08-177): there the
    /// players decide.
    pub(super) fn open_players(&mut self) {
        let mut screen = SlotScreen::new(SlotMode::Players, self.other_players());
        screen.set_note(if self.is_on_a_server() {
            Some(VOTE_NOTE.to_owned())
        } else {
            self.coop.as_ref().and_then(|c| c.invite_line())
        });
        self.slots = Some(screen);
    }

    /// The others in the game this machine hosts, or on the server it is a guest of, by seat; else none.
    pub(super) fn other_players(&self) -> Vec<SlotEntry> {
        match (&self.coop, &self.phase) {
            (Some(coop), Some(super::Phase::Playing(p)))
                if !coop.is_client() || super::nobody_hosts(&p.session) =>
            {
                player_entries(&rows_of(coop, &p.session))
            }
            _ => Vec::new(),
        }
    }

    /// Keep the list of players on the screen as it is in the game, which goes on under the menu.
    pub(super) fn refresh_players(&mut self) {
        if self.slots.as_ref().map(SlotScreen::mode) != Some(SlotMode::Players) {
            return;
        }
        let entries = self.other_players();
        if let Some(screen) = &mut self.slots {
            screen.refresh_entries(entries);
        }
    }

    /// Says the `word` of a vote to the server; `false` when it cannot be sent.
    fn vote(&mut self, word: &str) -> bool {
        match (&mut self.coop, &mut self.phase) {
            (Some(coop), Some(super::Phase::Playing(p))) => coop.say(&mut p.session, word),
            _ => false,
        }
    }

    /// "CHANGE LEVEL" of the pause menu on a server that lets its players choose (T10-151).
    pub(super) fn open_level_vote(&mut self) {
        self.slots = Some(level_vote(&self.levels));
    }

    /// This player's vote for the level `id`.
    pub(super) fn vote_for_level(&mut self, id: &str) {
        let voted = self.vote(&format!("{} {id}", super::dedicated::MAP_WORD));
        let Some(screen) = &mut self.slots else {
            return;
        };
        let name = screen.focused().map_or(id, |e| &e.name);
        let text = if voted {
            format!("You voted for {name}.")
        } else {
            "Not sent: the host does not answer.".to_owned()
        };
        screen.set_message(&text);
    }

    /// Throw out the player of the list's entry `chosen`, if he still sits where he sat. On a server it is this player's vote for it.
    pub(super) fn throw_out(&mut self, chosen: &str) {
        if self.is_on_a_server() {
            let is_there = self.other_players().iter().any(|e| e.file == chosen);
            let name = chosen.split_once(':').map_or("", |(_, name)| name);
            let word = format!("{} {name}", super::dedicated::KICK_WORD);
            let voted = is_there && self.vote(&word);
            let text = match (is_there, voted) {
                (true, true) => format!("You voted to throw {name} out."),
                (true, false) => "Not sent: the host does not answer.".to_owned(),
                (false, _) => "That player has left.".to_owned(),
            };
            if let Some(screen) = &mut self.slots {
                screen.set_message(&text);
            }
            return;
        }
        let seat = self
            .other_players()
            .iter()
            .any(|e| e.file == chosen)
            .then(|| chosen.split_once(':')?.0.parse().ok())
            .flatten();
        let name = seat.and_then(|slot| self.coop.as_mut()?.kick(slot));
        if let Some(screen) = &mut self.slots {
            match name {
                Some(name) => screen.set_message(&format!("{name} was thrown out.")),
                None => screen.set_message("That player has left."),
            }
        }
    }

    /// Whether the screen is up and a text field has the focus (the keyboard types, the console key does not open).
    pub(super) fn coop_typing(&self) -> bool {
        self.coop_screen.as_ref().is_some_and(CoopMenu::typing)
    }

    /// A pointer or navigation input while the screen is up.
    pub(super) fn coop_ui_input(&mut self, input: UiInput) {
        self.coop_input(WizardInput::Ui(input));
    }

    /// Keys and typed text while the screen is up. F12 still takes a screenshot.
    pub(super) fn coop_key_input(&mut self, input: &InputEvent) {
        if let InputEvent::Key {
            key: KeyCode::F12,
            pressed: true,
            repeat,
        } = input
        {
            self.key_pressed(KeyCode::F12, *repeat);
            return;
        }
        // T10-150: the keys of the server list's two side actions.
        if let InputEvent::Key {
            key,
            pressed: true,
            repeat: false,
        } = input
            && let Some(screen) = &mut self.coop_screen
            && match key {
                KeyCode::F2 => screen.specify_ip(),
                KeyCode::Insert => screen.create_from_list(),
                _ => false,
            }
        {
            return;
        }
        let typing = self.coop_typing();
        if let Some(input) = self.wizard_keys.map(input, typing) {
            self.coop_input(input);
        }
    }

    fn coop_input(&mut self, input: WizardInput) {
        let Some(command) = self.coop_screen.as_mut().and_then(|s| s.handle(input)) else {
            return;
        };
        match command {
            CoopMenuCommand::Back => {
                self.profile_characters_back();
                self.coop_screen = None;
                self.coop_ux.search = None;
            }
            CoopMenuCommand::Paste => {
                let text = self.wizard_keys.clipboard_text();
                if let Some(screen) = &mut self.coop_screen {
                    screen.paste_address(text.as_deref());
                }
            }
            CoopMenuCommand::Start(request) => self.coop_start(&request),
        }
    }

    /// Begin the game the screen asked for: the settings are those the flags would have made, then the level loads.
    pub(super) fn coop_start(&mut self, request: &CoopRequest) {
        let args = args_of(request);
        // T08-145: the port is opened now, before anything else changes, not when the level has loaded: a port that cannot be had
        // keeps the player on the settings with a sentence that says so, and not in a game that looks hosted and is not.
        let hosted = if request.host {
            // A game of this process on the same port goes first (it may be the one this player just left).
            self.coop = None;
            // The seats of the game are made now.
            self.coop_ux.prefs.max_players = Some(request.max_players);
            crate::coop_net::set_max_players(self.coop_ux.prefs.host_max_players());
            match crate::coop_app::CoopApp::start(&args, &request.level) {
                Ok(coop) => Some(coop),
                Err(e) => {
                    tracing::warn!("co-op: not hosted: {e}");
                    if let Some(screen) = &mut self.coop_screen {
                        screen
                            .show_host_problem(&ss2_ui::coop_addr::host_port_problem(request.port));
                    }
                    return;
                }
            }
        } else {
            None
        };
        tracing::info!(host = request.host, level = %request.level, "co-op: started from the menu");
        self.coop_name = Some(request.name.clone());
        // T08-062: remember what was typed for the next time.
        self.coop_ux.prefs.name = Some(request.name.clone());
        self.coop_ux.keep_character(request.character);
        if request.host {
            self.coop_ux.host_password.clone_from(&request.password);
            self.coop_ux.prefs.port = Some(request.port);
            if let Some(chosen) = Difficulty::ALL.get(usize::from(request.difficulty)) {
                self.game.gameplay.difficulty = *chosen;
            }
            // T10-151: the rules are the Game page's own, so they are kept as those are.
            let rules = crate::coop_setup::chosen(self.game.rules, &request.rules);
            if rules != self.game.rules {
                self.game.rules = rules;
                self.save_options_file();
            }
        } else {
            self.coop_ux.join_password.clone_from(&request.password);
            self.coop_ux.prefs.address = Some(request.address.clone());
        }
        if let Some(path) = &self.coop_ux.path {
            self.coop_ux.prefs.save(path);
        }
        self.coop_ux.joined = !request.host;
        self.coop = None;
        self.coop_done = false;
        self.coop_from_menu = true;
        self.coop_menu_args = Some(args.clone());
        self.coop_screen = None;
        self.coop_ux.search = None;
        self.pending_carry = None;
        if let Some(coop) = hosted {
            // The connection is open while the level loads: it is kept up as it is between two levels of a hosted game.
            self.enter_coop(coop);
            self.start_loading(&request.level);
        } else {
            // T08-049: a joining player's level is the host's: connect first, the level loads when it is announced.
            self.coop_menu_args = None;
            self.begin_coop_wait(&args);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(host: bool, address: &str) -> CoopRequest {
        CoopRequest {
            host,
            level: "1_1_jungle".into(),
            port: 25601,
            max_players: 4,
            difficulty: 2,
            address: address.into(),
            password: String::new(),
            name: "Ann".into(),
            character: 0,
            rules: Vec::new(),
        }
    }

    #[test]
    fn the_screen_makes_the_arguments_the_flags_make() {
        let host = args_of(&request(true, ""));
        assert_eq!(host.role, CoopRole::Host { port: 25601 });
        assert_eq!(host.name, "Ann");
        let join = args_of(&request(false, "192.168.1.20"));
        assert_eq!(
            join.role,
            CoopRole::Client {
                addr: "192.168.1.20:25600".into()
            }
        );
        let join = args_of(&request(false, "host.example:3000"));
        assert_eq!(
            join.role,
            CoopRole::Client {
                addr: "host.example:3000".into()
            }
        );
    }

    #[test]
    fn the_players_page_lists_everybody_but_the_host_with_seat_name_and_ping() {
        let row = |slot, name: &str, ping_us, local| Row {
            slot,
            name: name.into(),
            alive: true,
            loss_permille: None,
            kills: Some(3),
            deaths: 0,
            ping_us,
            local,
        };
        let entries = player_entries(&[
            row(0, "Sam", None, true),
            row(1, "Ann", Some(34_500), false),
            row(3, "Bo: 2", None, false),
        ]);
        let shown: Vec<[&str; 3]> = entries
            .iter()
            .map(|e| [e.file.as_str(), &e.name, &e.age])
            .collect();
        assert_eq!(
            shown,
            [["1:Ann", "Ann", "34 ms"], ["3:Bo: 2", "Bo: 2", "-"]]
        );
    }

    #[test]
    fn a_bare_ipv6_address_gets_brackets_before_the_port() {
        use crate::coop_runtime::with_default_port;
        assert_eq!(with_default_port("fe80::1"), "[fe80::1]:25600");
        assert_eq!(with_default_port("[::1]"), "[::1]:25600");
        assert_eq!(with_default_port("[::1]:27000"), "[::1]:27000");
        assert_eq!(with_default_port("host:27000"), "host:27000");
        assert_eq!(with_default_port("host"), "host:25600");
        assert_eq!(
            with_default_port("tcp://0.tcp.eu.ngrok.io:12345"),
            "tcp://0.tcp.eu.ngrok.io:12345"
        );
    }
}

#[cfg(test)]
#[path = "app_coop_join_tests.rs"]
mod join_tests;
