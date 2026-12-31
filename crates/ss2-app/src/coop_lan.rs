//! The network side of the co-op host and join screens (T08-062): this machine's LAN addresses and the remembered join
//! address and name. Nothing here talks to an outside service.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::Path;

/// Private targets whose route tells which interface would be used (a UDP `connect` sends nothing).
const PROBES: [Ipv4Addr; 5] = [
    Ipv4Addr::new(192, 168, 0, 1),
    Ipv4Addr::new(192, 168, 1, 1),
    Ipv4Addr::new(10, 0, 0, 1),
    Ipv4Addr::new(172, 16, 0, 1),
    Ipv4Addr::new(100, 64, 0, 1),
];

/// The IPv4 address the system would use to reach `target`, without sending anything.
fn route_address(target: Ipv4Addr) -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket
        .connect(SocketAddr::new(IpAddr::V4(target), 9))
        .ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(a) => Some(a),
        IpAddr::V6(_) => None,
    }
}

/// The LAN addresses of this machine that friends can join, found with the route trick over a few private targets (std only; an
/// interface with no route to any of them is missed).
pub(crate) fn lan_addresses() -> Vec<Ipv4Addr> {
    let found: Vec<Ipv4Addr> = PROBES.iter().filter_map(|t| route_address(*t)).collect();
    ss2_ui::coop_addr::usable_lan(&found)
}

fn parse_flag(text: &str) -> Option<bool> {
    match text {
        "true" | "on" => Some(true),
        "false" | "off" => Some(false),
        _ => None,
    }
}

/// What is remembered between runs: the last address joined and the player's name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CoopPrefs {
    pub(crate) address: Option<String>,
    pub(crate) name: Option<String>,
    /// Who the player looks like ([`ss2_game::player_look`], T09-009); none is Sam.
    pub(crate) character: Option<String>,
    /// The UDP port a hosted game listens on (the options screen's Network page, T10-012b).
    pub(crate) port: Option<u16>,
    /// The most players of a hosted game, the host's seat included.
    pub(crate) max_players: Option<u8>,
    /// Whether the `net_graph` overlay starts on.
    pub(crate) net_graph: Option<bool>,
    /// Whether the scoreboard shows ping and loss.
    pub(crate) scoreboard_ping: Option<bool>,
    /// Whether a hosted game asks the router to forward its UDP port (UPnP, T08-087). Off unless chosen: it opens a port to the internet.
    pub(crate) open_router_port: Option<bool>,
    /// Whether the games this player joins are recorded (T08-025b). Off unless chosen.
    pub(crate) record_games: Option<bool>,
    /// Whether the game asks at its start for a newer version (T12-029). On unless switched off.
    pub(crate) look_for_updates: Option<bool>,
}

/// The port of a hosted game when none was chosen.
pub(crate) const DEFAULT_HOST_PORT: u16 = crate::coop_runtime::DEFAULT_PORT;
/// The fewest and the most players a hosted game takes.
pub(crate) const PLAYER_LIMITS: (u8, u8) = (2, 8);
/// The most players of a hosted game when none was chosen.
pub(crate) const DEFAULT_MAX_PLAYERS: u8 = 4;
/// What every player was called until he typed a name of his own (0.1.0). A host lets nobody in under a name that is taken, so the
/// second of two friends who left it alone was turned away; it counts as no name now (T08-139).
pub(crate) const EVERYBODYS_NAME: &str = "Sam";

/// The name of a player who has not chosen one: Sam and three digits, others on each machine and in each call.
pub(crate) fn first_name() -> String {
    use std::hash::{BuildHasher as _, RandomState};
    let number = 100 + RandomState::new().hash_one(EVERYBODYS_NAME) % 900;
    format!("{EVERYBODYS_NAME} {number}")
}

/// The lowest port the screen offers (below it the system's own ports).
pub(crate) const LOWEST_PORT: u16 = 1024;

impl CoopPrefs {
    /// The port to host on: the chosen one if it is a usable port, else the default.
    pub(crate) fn host_port(&self) -> u16 {
        self.port
            .filter(|p| *p >= LOWEST_PORT)
            .unwrap_or(DEFAULT_HOST_PORT)
    }

    /// The most players of a hosted game, within [`PLAYER_LIMITS`].
    pub(crate) fn host_max_players(&self) -> u8 {
        self.max_players
            .unwrap_or(DEFAULT_MAX_PLAYERS)
            .clamp(PLAYER_LIMITS.0, PLAYER_LIMITS.1)
    }

    /// Whether the net graph starts on (off unless chosen).
    pub(crate) fn net_graph_on(&self) -> bool {
        self.net_graph.unwrap_or(false)
    }

    /// Whether the scoreboard shows ping and loss (on unless switched off).
    pub(crate) fn scoreboard_ping_on(&self) -> bool {
        self.scoreboard_ping.unwrap_or(true)
    }

    /// Whether a hosted game asks the router to forward its port (off unless chosen).
    pub(crate) fn router_port_on(&self) -> bool {
        self.open_router_port.unwrap_or(false)
    }

    /// Whether the games he joins are recorded (off unless chosen).
    pub(crate) fn records_games(&self) -> bool {
        self.record_games.unwrap_or(false)
    }

    /// Whether the game asks at its start for a newer version (on unless switched off).
    pub(crate) fn looks_for_updates(&self) -> bool {
        self.look_for_updates.unwrap_or(true)
    }
}

impl CoopPrefs {
    /// Reads `address = "..."` and `name = "..."` lines (anything else is ignored).
    pub(crate) fn parse(text: &str) -> Self {
        let mut prefs = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim().trim_matches('"').to_owned();
            if value.is_empty() {
                continue;
            }
            match key.trim() {
                "address" => prefs.address = Some(value),
                "name" => prefs.name = Some(value),
                "character" => prefs.character = Some(value),
                "port" => prefs.port = value.parse().ok(),
                "max_players" => prefs.max_players = value.parse().ok(),
                "net_graph" => prefs.net_graph = parse_flag(&value),
                "scoreboard_ping" => prefs.scoreboard_ping = parse_flag(&value),
                "open_router_port" => prefs.open_router_port = parse_flag(&value),
                "record_games" => prefs.record_games = parse_flag(&value),
                "look_for_updates" => prefs.look_for_updates = parse_flag(&value),
                _ => {}
            }
        }
        prefs
    }

    /// The file's text.
    pub(crate) fn render(&self) -> String {
        let clean = |s: &str| s.replace(['"', '\n', '\r'], "");
        let mut out = String::from("# Co-op: what the multiplayer screen remembers.\n");
        if let Some(a) = &self.address {
            out.push_str(&format!("address = \"{}\"\n", clean(a)));
        }
        if let Some(n) = &self.name {
            out.push_str(&format!("name = \"{}\"\n", clean(n)));
        }
        if let Some(c) = &self.character {
            out.push_str(&format!("character = \"{}\"\n", clean(c)));
        }
        if let Some(p) = self.port {
            out.push_str(&format!("port = {p}\n"));
        }
        if let Some(n) = self.max_players {
            out.push_str(&format!("max_players = {n}\n"));
        }
        if let Some(on) = self.net_graph {
            out.push_str(&format!("net_graph = {on}\n"));
        }
        if let Some(on) = self.scoreboard_ping {
            out.push_str(&format!("scoreboard_ping = {on}\n"));
        }
        if let Some(on) = self.open_router_port {
            out.push_str(&format!("open_router_port = {on}\n"));
        }
        if let Some(on) = self.record_games {
            out.push_str(&format!("record_games = {on}\n"));
        }
        if let Some(on) = self.look_for_updates {
            out.push_str(&format!("look_for_updates = {on}\n"));
        }
        out
    }

    /// Loads the file; missing or unreadable (which is kept under another name, T10-208) gives the empty value.
    pub(crate) fn load(path: &Path) -> Self {
        let Some(bytes) = ss2_core::replace::read_or_set_aside(path) else {
            return Self::default();
        };
        match std::str::from_utf8(&bytes) {
            Ok(text) if !text.contains('\0') => Self::parse(text),
            _ => {
                ss2_core::replace::set_aside(path, &"it is not a text");
                Self::default()
            }
        }
    }

    /// T08-139: gives the player a name to begin with, unless he has one. It is written down with the next thing that is.
    pub(crate) fn named(mut self) -> Self {
        if self.name.as_deref().is_none_or(|n| n == EVERYBODYS_NAME) {
            self.name = Some(first_name());
        }
        self
    }

    /// Saves the file whole or not at all (a failure leaves the old one); the run goes on, and the player is told once.
    pub(crate) fn save(&self, path: &Path) {
        crate::write_trouble::report(
            crate::write_trouble::Kind::Settings,
            path,
            crate::write_trouble::write_replacing(path, self.render().as_bytes()),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefs_round_trip_and_ignore_junk() {
        let p = CoopPrefs {
            address: Some("192.168.1.20:25600".into()),
            name: Some("Ann".into()),
            character: Some("groovygregory".into()),
            port: Some(26000),
            max_players: Some(6),
            net_graph: Some(true),
            scoreboard_ping: Some(false),
            open_router_port: Some(true),
            record_games: Some(true),
            look_for_updates: Some(false),
        };
        assert_eq!(CoopPrefs::parse(&p.render()), p);
        assert_eq!(CoopPrefs::parse("junk\nname = \n"), CoopPrefs::default());
    }

    /// T08-139: two who never typed a name can play with each other.
    #[test]
    fn who_has_no_name_gets_one_of_his_own() {
        let names: std::collections::BTreeSet<String> = (0..40).map(|_| first_name()).collect();
        assert!(names.len() > 20, "{names:?}");
        assert!(names.iter().all(|n| {
            n.strip_prefix("Sam ").is_some_and(|d| d.len() == 3)
                && n.chars().count() <= ss2_ui::coop_menu::MAX_NAME_CHARS
        }));
        let of = |name: Option<&str>| {
            let name = name.map(str::to_owned);
            let prefs = CoopPrefs {
                name,
                ..CoopPrefs::default()
            };
            prefs.named().name.unwrap()
        };
        assert!(of(None).starts_with("Sam "));
        assert!(of(Some("Sam")).starts_with("Sam "), "the name of 0.1.0");
        assert_eq!(of(Some("Ann")), "Ann");
        assert_eq!(of(Some("Sam 417")), "Sam 417");
    }

    #[test]
    fn the_host_values_are_kept_inside_what_the_screen_offers() {
        let none = CoopPrefs::default();
        assert_eq!(none.host_port(), 25600);
        assert_eq!(none.host_max_players(), 4);
        assert!(!none.net_graph_on());
        assert!(none.scoreboard_ping_on());
        assert!(!none.router_port_on(), "a port is never opened unasked");
        let odd = CoopPrefs::parse(
            "port = 80\nmax_players = 200\nnet_graph = maybe\nscoreboard_ping = off\n",
        );
        assert_eq!(odd.host_port(), 25600, "a system port is not used");
        assert_eq!(odd.host_max_players(), 8);
        assert_eq!(odd.net_graph, None);
        assert!(!odd.scoreboard_ping_on());
        assert_eq!(CoopPrefs::parse("max_players = 1").host_max_players(), 2);
    }

    #[test]
    fn the_route_probe_never_returns_an_unusable_address() {
        for a in lan_addresses() {
            assert!(!a.is_loopback() && !a.is_unspecified());
        }
    }
}
