//! T08-019b: finding LAN games from the app. A hosted game holds a [`HostBeacon`] that answers searches; the Join form
//! holds a [`LanSearch`]. The messages are `ss2_net::discovery`, the sockets `ss2_transport::lan`, the packet is in
//! `docs/PROTOCOL.md`.

use std::hash::{BuildHasher, Hasher, RandomState};
use std::net::{Ipv4Addr, SocketAddr};

use ss2_net::discovery::{MAX_MAP, MAX_NAME, ServerInfo};
use ss2_net::protocol::Compat;
use ss2_transport::{DISCOVERY_PORT, LanBrowser, LanResponder};
use ss2_ui::coop_menu::FoundGame;

use crate::coop_net::{self, AppClock, MOD_HASH};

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

/// What a hosted game answers.
fn host_info(port: u16, name: &str, level: &str, players: usize, max_players: u8) -> ServerInfo {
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
        mods_hash: MOD_HASH,
        password: false,
    }
}

/// The answering side of a hosted game.
pub(crate) struct HostBeacon {
    responder: LanResponder,
    port: u16,
    max_players: u8,
}

impl HostBeacon {
    /// Listens for searches for the game on UDP `port`. `None` (and a log line) when the discovery port is taken: the
    /// game goes on, friends type the address.
    pub(crate) fn open(port: u16) -> Option<Self> {
        let max_players = coop_net::max_players();
        let at = SocketAddr::from((Ipv4Addr::UNSPECIFIED, DISCOVERY_PORT));
        match LanResponder::bind(at, host_info(port, "", "", 1, max_players)) {
            Ok(responder) => Some(Self {
                responder,
                port,
                max_players,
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
        self.responder
            .set_info(host_info(self.port, name, level, players, self.max_players));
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
                compatible: matches!(e.compat, Compat::Compatible(_)),
            })
            .collect();
        // Joinable first, then by name: the order does not jump from scan to scan.
        games.sort_by(|a, b| {
            (!a.compatible, &a.name, &a.address).cmp(&(!b.compatible, &b.name, &b.address))
        });
        games
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_host_answers_is_always_valid() {
        let long = "é".repeat(40);
        let info = host_info(25600, &long, &"m".repeat(80), 300, 4);
        assert_eq!(info.validate(), Ok(()));
        assert_eq!((info.players, info.max_players), (4, 4));
        assert_eq!(host_info(25600, "\n", "", 1, 4).name, "Sam");
    }
}
