//! The sockets of the LAN game search (T08-019b). The messages, the rate limits and the list of answers are
//! [`ss2_net::discovery`]; this module only moves their datagrams.
//!
//! A hosted game holds a [`LanResponder`], which **only replies** to queries (never longer than the query, limited
//! per source address and overall). The join screen holds a [`LanBrowser`], which broadcasts queries and collects
//! the replies. Neither blocks.

use std::io::{self, ErrorKind};
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};

use ss2_net::discovery::{
    Announcer, Handled, MAX_DATAGRAM, RateLimit, Scanner, ServerEntry, ServerInfo,
};
use ss2_net::protocol::Handshake;

/// The UDP port a hosting game listens on for search queries (the game port is another one, 25600 by default).
pub const DISCOVERY_PORT: u16 = 25599;

/// The most datagrams one poll reads, so a flood cannot hold up a frame.
const MAX_PER_POLL: usize = 64;

/// Reads what is waiting on `socket` and hands each datagram to `each`.
fn drain(socket: &UdpSocket, mut each: impl FnMut(SocketAddr, &[u8])) {
    // One byte more than a discovery datagram may be, so a longer one is seen as too long.
    let mut buf = [0u8; MAX_DATAGRAM + 1];
    for _ in 0..MAX_PER_POLL {
        match socket.recv_from(&mut buf) {
            Ok((n, from)) => each(from, &buf[..n]),
            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
            // An oversized datagram, or (Windows) the refusal of an earlier send: go on to the next one.
            Err(_) => {}
        }
    }
}

/// The host's side: answers search queries with what the game says about itself.
pub struct LanResponder {
    socket: UdpSocket,
    announcer: Announcer,
}

impl LanResponder {
    /// Listens on `addr` (the game uses `0.0.0.0:`[`DISCOVERY_PORT`]).
    ///
    /// # Errors
    /// The port is taken (another hosted game on this PC) or cannot be opened.
    pub fn bind(addr: SocketAddr, info: ServerInfo) -> io::Result<Self> {
        let socket = UdpSocket::bind(addr)?;
        socket.set_nonblocking(true)?;
        Ok(Self {
            socket,
            announcer: Announcer::new(info, RateLimit::default()),
        })
    }

    /// The address listened on.
    ///
    /// # Errors
    /// The socket cannot say.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    /// Changes what is answered (players come and go, the level changes).
    pub fn set_info(&mut self, info: ServerInfo) {
        if *self.announcer.info() != info {
            self.announcer.set_info(info);
        }
    }

    /// Answers the queries that arrived; `now_us` is a monotonic clock (for the rate limits).
    pub fn poll(&mut self, now_us: u64) {
        let Self { socket, announcer } = self;
        drain(socket, |from, datagram| {
            if let Handled::Reply(reply) = announcer.handle(now_us, from, datagram) {
                // A lost reply is asked for again by the next scan.
                let _ = socket.send_to(&reply, from);
            }
        });
    }
}

/// The joining player's side: asks who is hosting and keeps the answers.
pub struct LanBrowser {
    sockets: Vec<UdpSocket>,
    scanner: Scanner,
}

impl LanBrowser {
    /// Opens one socket per address of `interfaces` (a broadcast then leaves through that interface), or one on any
    /// address when there is none. `local` is what this build speaks.
    ///
    /// # Errors
    /// No socket could be opened.
    pub fn open(local: Handshake, interfaces: &[Ipv4Addr]) -> io::Result<Self> {
        let open = |ip: Ipv4Addr| -> io::Result<UdpSocket> {
            let socket = UdpSocket::bind((ip, 0))?;
            socket.set_broadcast(true)?;
            socket.set_nonblocking(true)?;
            Ok(socket)
        };
        let mut sockets: Vec<UdpSocket> =
            interfaces.iter().filter_map(|ip| open(*ip).ok()).collect();
        if sockets.is_empty() {
            sockets.push(open(Ipv4Addr::UNSPECIFIED)?);
        }
        Ok(Self {
            sockets,
            scanner: Scanner::new(local),
        })
    }

    /// Sends a new query to `targets`; answers to it are accepted for `timeout_us`.
    pub fn scan(&mut self, now_us: u64, nonce: u64, timeout_us: u64, targets: &[SocketAddr]) {
        let query = self.scanner.start(now_us, nonce, timeout_us);
        for socket in &self.sockets {
            for target in targets {
                // An interface without a route to the target refuses; the others still ask.
                let _ = socket.send_to(&query, target);
            }
        }
    }

    /// Takes in the answers that arrived and forgets games silent for `max_age_us`.
    pub fn poll(&mut self, now_us: u64, max_age_us: u64) {
        let Self { sockets, scanner } = self;
        for socket in sockets {
            drain(socket, |from, datagram| {
                // What is not an answer to the running scan is counted by the scanner and dropped.
                let _ = scanner.on_datagram(now_us, from, datagram);
            });
        }
        scanner.list_mut().expire(now_us, max_age_us);
    }

    /// The games found, by address.
    pub fn found(&self) -> impl Iterator<Item = &ServerEntry> {
        self.scanner.list().entries()
    }
}

#[cfg(test)]
mod tests {
    use std::net::IpAddr;
    use std::time::{Duration, Instant};

    use ss2_net::protocol::{Compat, ProtocolVersion};

    use super::*;

    fn local() -> Handshake {
        Handshake {
            version: ProtocolVersion::new(0, 1),
            schema_hash: 7,
        }
    }

    fn info(schema_hash: u64) -> ServerInfo {
        ServerInfo {
            name: "Ann".into(),
            map: "1_1_jungle".into(),
            mode: "coop".into(),
            players: 1,
            max_players: 4,
            port: 25600,
            protocol: ProtocolVersion::new(0, 1),
            schema_hash,
            mods_hash: 0,
            password: false,
        }
    }

    // Loopback only: a test never broadcasts on the real network.
    #[test]
    fn a_host_on_loopback_is_found_and_a_different_build_is_marked() {
        let any_loopback = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
        let mut same = LanResponder::bind(any_loopback, info(7)).unwrap();
        let other_info = ServerInfo {
            port: 25601,
            ..info(8)
        };
        let mut other = LanResponder::bind(any_loopback, other_info).unwrap();
        let targets = [same.local_addr().unwrap(), other.local_addr().unwrap()];
        let mut browser = LanBrowser::open(local(), &[Ipv4Addr::LOCALHOST]).unwrap();
        let start = Instant::now();
        browser.scan(0, 42, 10_000_000, &targets);
        while browser.found().count() < 2 && start.elapsed() < Duration::from_secs(5) {
            let now = start.elapsed().as_micros() as u64;
            same.poll(now);
            other.poll(now);
            browser.poll(now, 10_000_000);
            std::thread::sleep(Duration::from_millis(2));
        }
        let found: Vec<(u16, bool)> = browser
            .found()
            .map(|e| (e.addr.port(), matches!(e.compat, Compat::Compatible(_))))
            .collect();
        assert_eq!(found, [(25600, true), (25601, false)]);
        // Silent hosts drop out of the list.
        browser.poll(60_000_000, 10_000_000);
        assert_eq!(browser.found().count(), 0);
    }
}
