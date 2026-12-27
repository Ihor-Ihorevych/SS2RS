//! T08-019b: finding LAN games from the app. A hosted game holds a [`HostBeacon`] that answers searches; the Join form
//! holds a [`LanSearch`]. The messages are `ss2_net::discovery`, the sockets `ss2_transport::lan`, the packet is in
//! `docs/PROTOCOL.md`.

use std::hash::{BuildHasher, Hasher, RandomState};
use std::net::{Ipv4Addr, SocketAddr};

use ss2_net::discovery::{MAX_MAP, MAX_NAME, ServerInfo};
use ss2_net::protocol::Compat;
use ss2_transport::{DISCOVERY_PORT, LanBrowser, LanResponder};
use ss2_ui::coop_menu::{Build, FoundGame};

use crate::coop_net::{self, AppClock};

/// How often the Join form asks again.
const SCAN_EVERY_US: u64 = 2_000_000;
/// How long a game that stopped answering stays listed.
const FORGET_AFTER_US: u64 = 7_000_000;

/// `text` without control characters, cut to at most `max` bytes at a character boundary.
fn clip(text: &str, max: usize) -> String {
    let mut out = String::new();
    for c in text.chars().filter(|c| !c.is_control()) {
        if out.len() + c.len_utf8() > max {
            break;
        }
        out.push(c);
    }
    out
}

/// The mark of a found game (T08-080): its build, then (T13-006) whether it plays with the same mods as this game (`mods_hash` is
/// what its answer says, [`coop_net::mod_hash`] is ours).
fn build_of(compat: &Compat, mods_hash: u64) -> Build {
    match compat {
        Compat::Compatible(_) if coop_net::mods_differ(mods_hash) => Build::OtherMods,
        Compat::Compatible(_) => Build::Same,
        Compat::VersionMismatch { local, remote } if remote < local => Build::Older,
        Compat::VersionMismatch { .. } => Build::Newer,
        Compat::SchemaMismatch { .. } => Build::Other,
    }
}

/// What a hosted game answers.
fn host_info(
    port: u16,
    name: &str,
    level: &str,
    players: usize,
    max_players: u8,
    locked: bool,
) -> ServerInfo {
    let ours = coop_net::handshake();
    let mut name = clip(name, MAX_NAME);
    if name.is_empty() {
        "Sam".clone_into(&mut name);
    }
    ServerInfo {
        name,
        map: clip(level, MAX_MAP),
        mode: "coop".to_owned(),
        players: u8::try_from(players).unwrap_or(u8::MAX).min(max_players),
        max_players,
        port,
        protocol: ours.version,
        schema_hash: ours.schema_hash,
        mods_hash: coop_net::mod_hash(),
        password: locked,
    }
}

/// How many players a hosted game lists: the clients, and the host's own player unless it is a dedicated server (T08-020b), where
/// nobody plays on the host's machine.
pub(crate) fn players_listed(clients: usize, dedicated: bool) -> usize {
    clients + usize::from(!dedicated)
}

/// The answering side of a hosted game.
pub(crate) struct HostBeacon {
    responder: LanResponder,
    port: u16,
    max_players: u8,
    locked: bool,
}

impl HostBeacon {
    /// Listens for searches for the game on UDP `port`, which takes `max_players`. `None` (and a log line) when the discovery port is taken: the
    /// game goes on, friends type the address.
    pub(crate) fn open(port: u16, locked: bool, max_players: u8) -> Option<Self> {
        Self::open_at(
            SocketAddr::from((coop_net::LISTEN, DISCOVERY_PORT)),
            port,
            locked,
            max_players,
        )
    }

    /// As [`open`](Self::open) on another discovery address (a test listens on loopback, on a port the system picks).
    fn open_at(at: SocketAddr, port: u16, locked: bool, max_players: u8) -> Option<Self> {
        match LanResponder::bind(at, host_info(port, "", "", 1, max_players, locked)) {
            Ok(responder) => Some(Self {
                responder,
                port,
                max_players,
                locked,
            }),
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    "co-op: this game is not listed on the network (UDP port {DISCOVERY_PORT} is not free)"
                );
                None
            }
        }
    }

    pub(crate) fn poll(&mut self, now_us: u64, name: &str, level: &str, players: usize) {
        self.responder.set_info(host_info(
            self.port,
            name,
            level,
            players,
            self.max_players,
            self.locked,
        ));
        self.responder.poll(now_us);
    }
}

/// The search of the Join form.
pub(crate) struct LanSearch {
    /// `None` when no socket could be opened: the form stays for typing.
    browser: Option<LanBrowser>,
    clock: AppClock,
    next_scan_us: u64,
}

impl Default for LanSearch {
    fn default() -> Self {
        let browser = LanBrowser::open(coop_net::handshake(), &crate::coop_lan::lan_addresses())
            .map_err(|e| tracing::warn!(error = %e, "co-op: cannot search the network"))
            .ok();
        Self {
            browser,
            clock: AppClock::new(),
            next_scan_us: 0,
        }
    }
}

impl LanSearch {
    /// Called every frame the form is up: asks now and then, and returns the games that answer.
    pub(crate) fn poll(&mut self) -> Vec<FoundGame> {
        let Some(browser) = &mut self.browser else {
            return Vec::new();
        };
        let now = self.clock.now_us();
        browser.poll(now, FORGET_AFTER_US);
        if now >= self.next_scan_us {
            self.next_scan_us = now + SCAN_EVERY_US;
            // Unpredictable enough that a stranger cannot answer a query it has not seen.
            let mut hasher = RandomState::new().build_hasher();
            hasher.write_u64(now);
            // A test never broadcasts on the real network.
            let targets: &[SocketAddr] = if cfg!(test) {
                &[]
            } else {
                &[SocketAddr::new(
                    std::net::IpAddr::V4(Ipv4Addr::BROADCAST),
                    DISCOVERY_PORT,
                )]
            };
            browser.scan(now, hasher.finish(), SCAN_EVERY_US, targets);
        }
        let mut games: Vec<FoundGame> = browser
            .found()
            .map(|e| FoundGame {
                address: e.addr.to_string(),
                name: e.info.name.clone(),
                level: e.info.map.clone(),
                players: e.info.players,
                max_players: e.info.max_players,
                locked: e.info.password,
                build: build_of(&e.compat, e.info.mods_hash),
            })
            .collect();
        // Joinable first, then by name: the order does not jump from scan to scan.
        games.sort_by(|a, b| {
            (a.build != Build::Same, &a.name, &a.address).cmp(&(
                b.build != Build::Same,
                &b.name,
                &b.address,
            ))
        });
        games
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_net::protocol::{Handshake, check_handshake};
    use std::time::{Duration, Instant};

    /// A search over loopback, as the Join form makes it, of a beacon that says `players` of its game.
    fn found_by_a_search(name: &str, level: &str, players: usize, locked: bool) -> Vec<FoundGame> {
        let any = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
        let mut beacon = HostBeacon::open_at(any, 25600, locked, 7).expect("a free loopback port");
        let target = beacon.responder.local_addr().unwrap();
        let mut browser = LanBrowser::open(coop_net::handshake(), &[Ipv4Addr::LOCALHOST]).unwrap();
        browser.scan(0, 7, 10_000_000, &[target]);
        let start = Instant::now();
        while browser.found().count() < 1 && start.elapsed() < Duration::from_secs(5) {
            let now = start.elapsed().as_micros() as u64;
            beacon.poll(now, name, level, players);
            browser.poll(now, 10_000_000);
            std::thread::sleep(Duration::from_millis(2));
        }
        browser
            .found()
            .map(|e| FoundGame {
                address: e.addr.to_string(),
                name: e.info.name.clone(),
                level: e.info.map.clone(),
                players: e.info.players,
                max_players: e.info.max_players,
                locked: e.info.password,
                build: build_of(&e.compat, e.info.mods_hash),
            })
            .collect()
    }

    #[test]
    fn a_dedicated_server_does_not_list_a_player_of_its_own() {
        assert_eq!(players_listed(0, true), 0);
        assert_eq!(players_listed(3, true), 3);
        assert_eq!(players_listed(0, false), 1, "a host at home plays");
        assert_eq!(players_listed(3, false), 4);
    }

    #[test]
    fn a_server_answers_a_search_with_its_name_level_players_and_whether_it_asks_for_a_password() {
        let open = found_by_a_search("Our server", "1_1_jungle", players_listed(2, true), false);
        assert_eq!(open.len(), 1, "{open:?}");
        let game = &open[0];
        assert_eq!(
            (
                game.name.as_str(),
                game.level.as_str(),
                (game.players, game.max_players),
                game.locked
            ),
            ("Our server", "1_1_jungle", (2, 7), false)
        );
        assert_eq!(game.build, Build::Same);
        let locked = found_by_a_search("Private", "2_1_swamp", players_listed(0, true), true);
        assert_eq!(locked.len(), 1, "{locked:?}");
        assert_eq!((locked[0].players, locked[0].locked), (0, true));
    }

    #[test]
    fn what_a_host_answers_is_always_valid() {
        let long = "é".repeat(40);
        let info = host_info(25600, &long, &"m".repeat(80), 300, 4, false);
        assert_eq!(info.validate(), Ok(()));
        assert_eq!((info.players, info.max_players), (4, 4));
        assert_eq!(host_info(25600, "\n", "", 1, 4, true).name, "Sam");
    }

    #[test]
    fn a_host_of_another_build_is_marked_with_the_side_that_is_behind() {
        let ours = coop_net::handshake();
        let reply = host_info(25600, "Ann", "", 1, 4, true);
        let mark = |minor: u16, hash: u64| {
            let mut theirs = Handshake {
                version: reply.protocol,
                schema_hash: hash,
            };
            theirs.version.minor = minor;
            build_of(&check_handshake(&ours, &theirs), coop_net::mod_hash())
        };
        let (minor, hash) = (reply.protocol.minor, reply.schema_hash);
        assert_eq!(mark(minor, hash), Build::Same);
        assert_eq!(mark(1, hash), Build::Older);
        assert_eq!(mark(minor + 1, hash), Build::Newer);
        assert_eq!(mark(minor, hash ^ 1), Build::Other);
    }

    /// T13-006: a host of this build that plays with other mods is marked before the guest tries (this test runs with no mod on).
    #[test]
    fn a_host_with_other_mods_is_marked_before_the_join() {
        let ours = coop_net::handshake();
        let compat = check_handshake(&ours, &ours);
        assert_eq!(coop_net::mod_hash(), 0, "the tests run with no mod on");
        assert_eq!(build_of(&compat, 0), Build::Same);
        assert_eq!(build_of(&compat, 0x1234), Build::OtherMods);
        // A host of another build is told by its build first: that is what the guest has to fix.
        let mut older = ours;
        older.version.minor = 1;
        assert_eq!(
            build_of(&check_handshake(&ours, &older), 0x1234),
            Build::Older
        );
    }
}
