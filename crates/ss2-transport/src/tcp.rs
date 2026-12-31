//! Co-op datagrams over TCP (T08-086), for tunnel programs that carry TCP only (`ngrok tcp 25600`).
//!
//! UDP stays the transport of choice: a lost TCP segment holds back everything after it, so a bad line stutters more.
//! Each datagram is one frame: its length (`u16`, little endian, 1 to [`MAX_DATAGRAM`]) and its bytes.
//!
//! The host listens on the **loopback address only**: the tunnel program runs on the same PC, and nothing else on the
//! network can reach the port. What arrives through a tunnel comes from strangers too, so a connection with a bad length is
//! closed, a silent one is dropped, and the number of connections and the bytes held for each are bounded.

use std::collections::{BTreeMap, VecDeque};
use std::io::{self, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use ss2_net::session::PeerId;

use crate::udp::UdpTransport;
use crate::{MAX_DATAGRAM, Transport, TransportError};

/// The first [`PeerId`] of a TCP connection, far above those [`UdpTransport`] counts up from 1.
const FIRST_PEER: u64 = 1 << 62;
/// The most TCP connections a host keeps.
pub const MAX_CONNECTIONS: usize = 16;
/// The most bytes waiting to be sent on one connection; a datagram that does not fit is lost, as on a full UDP buffer.
const MAX_BACKLOG: usize = 64 * 1024;
/// The most bytes read from one connection at a time.
const MAX_READ: usize = 64 * 1024;
/// A connection the host heard nothing from for this long is closed.
const SILENT_US: u64 = 30_000_000;
/// A client that heard nothing from its host for this long connects anew (T08-137). A host in a game sends all the time and says
/// a word every 2 s when it has nothing to send, but the system calls a connection up for many minutes after its line has gone (a
/// phone on another network, a router that forgot it).
const HUNG_US: u64 = 5_000_000;
/// How long a client waits before it connects again.
const RETRY_US: u64 = 2_000_000;
/// How long one try to connect may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// One stream cut into datagrams.
struct Framed {
    stream: TcpStream,
    input: Vec<u8>,
    output: Vec<u8>,
    heard_us: u64,
}

impl Framed {
    fn new(stream: TcpStream, now_us: u64) -> io::Result<Self> {
        stream.set_nonblocking(true)?;
        stream.set_nodelay(true)?;
        Ok(Self {
            stream,
            input: Vec::new(),
            output: Vec::new(),
            heard_us: now_us,
        })
    }

    /// Queues one datagram and sends what the socket takes. `false`: the connection is gone.
    fn send(&mut self, bytes: &[u8]) -> bool {
        if let Ok(len) = u16::try_from(bytes.len())
            && len > 0
            && self.output.len() + 2 + bytes.len() <= MAX_BACKLOG
        {
            self.output.extend_from_slice(&len.to_le_bytes());
            self.output.extend_from_slice(bytes);
        }
        self.flush()
    }

    /// Sends what is waiting. `false`: the connection is gone.
    fn flush(&mut self) -> bool {
        let mut sent = 0;
        let alive = loop {
            if sent == self.output.len() {
                break true;
            }
            match self.stream.write(&self.output[sent..]) {
                Ok(0) => break false,
                Ok(n) => sent += n,
                Err(e) if e.kind() == ErrorKind::WouldBlock => break true,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => break false,
            }
        };
        self.output.drain(..sent);
        alive
    }

    /// Reads what has arrived and hands every whole datagram to `out`. `false`: the connection is gone or talks nonsense.
    fn receive(&mut self, now_us: u64, mut out: impl FnMut(Vec<u8>)) -> bool {
        let mut buf = [0u8; 4096];
        let mut read = 0;
        let mut alive = true;
        while read < MAX_READ {
            match self.stream.read(&mut buf) {
                Ok(0) => {
                    alive = false;
                    break;
                }
                Ok(n) => {
                    read += n;
                    self.heard_us = now_us;
                    self.input.extend_from_slice(&buf[..n]);
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => {
                    alive = false;
                    break;
                }
            }
        }
        let mut at = 0;
        while let Some(head) = self.input.get(at..at + 2) {
            let len = usize::from(u16::from_le_bytes([head[0], head[1]]));
            if len == 0 || len > MAX_DATAGRAM {
                return false;
            }
            let Some(body) = self.input.get(at + 2..at + 2 + len) else {
                break;
            };
            out(body.to_vec());
            at += 2 + len;
        }
        self.input.drain(..at);
        alive
    }
}

/// The host's side: a listener on the loopback address and the connections a tunnel program opened to it.
pub struct TcpHost {
    listener: TcpListener,
    peers: BTreeMap<PeerId, Framed>,
    next_id: u64,
    ready: VecDeque<(PeerId, Vec<u8>)>,
    now_us: u64,
}

impl TcpHost {
    /// Listens on `127.0.0.1:port` (port 0 picks one).
    ///
    /// # Errors
    /// The port could not be bound.
    pub fn bind(port: u16) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            peers: BTreeMap::new(),
            next_id: FIRST_PEER,
            ready: VecDeque::new(),
            now_us: 0,
        })
    }

    /// The address it listens on.
    ///
    /// # Errors
    /// The socket cannot say.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// Whether `peer` is an id this transport gives out.
    fn owns(peer: PeerId) -> bool {
        peer.0 >= FIRST_PEER
    }

    fn fresh_id(&mut self) -> PeerId {
        let id = PeerId(self.next_id);
        self.next_id += 1;
        id
    }

    fn pump(&mut self) {
        // Bounded: a flood of connections cannot hold the loop.
        for _ in 0..MAX_CONNECTIONS {
            let Ok((stream, _)) = self.listener.accept() else {
                break;
            };
            if self.peers.len() < MAX_CONNECTIONS
                && let Ok(framed) = Framed::new(stream, self.now_us)
            {
                let id = self.fresh_id();
                self.peers.insert(id, framed);
            }
        }
        let (now, ready) = (self.now_us, &mut self.ready);
        self.peers.retain(|&id, framed| {
            framed.receive(now, |bytes| ready.push_back((id, bytes)))
                && framed.flush()
                && now.saturating_sub(framed.heard_us) < SILENT_US
        });
    }
}

impl Transport for TcpHost {
    fn send(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), TransportError> {
        if bytes.len() > MAX_DATAGRAM {
            return Err(TransportError::TooLarge(bytes.len()));
        }
        // A closed connection is only a lost datagram, as with UDP: the session above notices the silence.
        if let Some(framed) = self.peers.get_mut(&to)
            && !framed.send(bytes)
        {
            self.peers.remove(&to);
        }
        Ok(())
    }

    fn recv(&mut self) -> Option<(PeerId, Vec<u8>)> {
        if self.ready.is_empty() {
            self.pump();
        }
        self.ready.pop_front()
    }

    /// The connection stays, under a new id, as a UDP address does: a refused or timed out player may try again on it.
    fn forget(&mut self, peer: PeerId) {
        self.ready.retain(|(from, _)| *from != peer);
        if let Some(framed) = self.peers.remove(&peer) {
            let id = self.fresh_id();
            self.peers.insert(id, framed);
        }
    }

    fn advance(&mut self, now_us: u64) {
        self.now_us = now_us;
    }

    fn tracked_peers(&self) -> usize {
        self.peers.len()
    }
}

/// Where a client's connection stands.
enum Link {
    /// A thread resolves the name and connects, so the game never waits for it.
    Connecting(Receiver<io::Result<TcpStream>>),
    Up(Framed),
    Down {
        retry_us: u64,
    },
}

/// The client's side: one connection to a tunnel's public address, opened again when it breaks.
pub struct TcpClient {
    addr: String,
    link: Link,
    ready: VecDeque<Vec<u8>>,
    now_us: u64,
}

impl TcpClient {
    /// The one peer of a client.
    pub const SERVER: PeerId = PeerId(FIRST_PEER);

    /// Starts to connect to `addr` (`HOST:PORT`). Datagrams sent before it is up are lost.
    pub fn connect(addr: &str) -> Self {
        Self {
            addr: addr.to_owned(),
            link: Self::dial(addr),
            ready: VecDeque::new(),
            now_us: 0,
        }
    }

    fn dial(addr: &str) -> Link {
        let (tx, rx) = channel();
        let addr = addr.to_owned();
        let work = move || {
            let result = addr.to_socket_addrs().and_then(|found| {
                let mut last = io::Error::new(ErrorKind::NotFound, "no address");
                for a in found {
                    match TcpStream::connect_timeout(&a, CONNECT_TIMEOUT) {
                        Ok(stream) => return Ok(stream),
                        Err(e) => last = e,
                    }
                }
                Err(last)
            });
            // The game may have given up on it.
            let _ = tx.send(result);
        };
        // Without a thread the sender is dropped, which reads as a failed try.
        let _ = std::thread::Builder::new()
            .name("coop-tcp-connect".into())
            .spawn(work);
        Link::Connecting(rx)
    }

    /// Moves the connection on.
    fn step(&mut self) {
        let down = Link::Down {
            retry_us: self.now_us + RETRY_US,
        };
        match &self.link {
            Link::Connecting(rx) => match rx.try_recv() {
                Ok(result) => {
                    self.link = result
                        .and_then(|s| Framed::new(s, self.now_us))
                        .map_or(down, Link::Up);
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.link = down,
            },
            Link::Down { retry_us } if self.now_us >= *retry_us => {
                self.link = Self::dial(&self.addr);
            }
            Link::Down { .. } | Link::Up(_) => {}
        }
    }

    fn drop_link(&mut self) {
        self.link = Link::Down {
            retry_us: self.now_us + RETRY_US,
        };
    }
}

impl Transport for TcpClient {
    fn send(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), TransportError> {
        if bytes.len() > MAX_DATAGRAM {
            return Err(TransportError::TooLarge(bytes.len()));
        }
        if to != Self::SERVER {
            return Err(TransportError::UnknownPeer(to));
        }
        self.step();
        if let Link::Up(framed) = &mut self.link
            && !framed.send(bytes)
        {
            self.drop_link();
        }
        Ok(())
    }

    fn recv(&mut self) -> Option<(PeerId, Vec<u8>)> {
        if self.ready.is_empty() {
            self.step();
            let (now, ready) = (self.now_us, &mut self.ready);
            if let Link::Up(framed) = &mut self.link
                && !(framed.receive(now, |bytes| ready.push_back(bytes)) && framed.flush())
            {
                self.drop_link();
            }
            // What had arrived is read by now, so a game that stood still does not take its own pause for the host's.
            if let Link::Up(framed) = &self.link
                && now.saturating_sub(framed.heard_us) >= HUNG_US
            {
                self.link = Link::Down { retry_us: now };
            }
        }
        self.ready.pop_front().map(|bytes| (Self::SERVER, bytes))
    }

    fn forget(&mut self, _peer: PeerId) {}

    fn advance(&mut self, now_us: u64) {
        self.now_us = now_us;
    }
}

/// What the app plays over: UDP, and TCP for a tunnel.
#[allow(clippy::large_enum_variant)] // one value per run
pub enum Socket {
    /// UDP alone (a client).
    Udp(UdpTransport),
    /// A host: UDP for everybody, TCP on the loopback address for a tunnel program.
    Host(UdpTransport, TcpHost),
    /// A client that joins through a tunnel.
    Tunnel(TcpClient),
}

impl Socket {
    /// The address of the UDP socket.
    ///
    /// # Errors
    /// There is none, or it cannot say.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        match self {
            Self::Udp(udp) | Self::Host(udp, _) => udp.local_addr(),
            Self::Tunnel(_) => Err(ErrorKind::NotConnected.into()),
        }
    }
}

impl Transport for Socket {
    fn origin(&self, peer: PeerId) -> Option<std::net::IpAddr> {
        match self {
            // The tunnel program is all that is seen of these.
            Self::Host(..) if TcpHost::owns(peer) => None,
            Self::Udp(udp) | Self::Host(udp, _) => udp.origin(peer),
            Self::Tunnel(_) => None,
        }
    }

    fn send(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), TransportError> {
        match self {
            Self::Host(_, tcp) if TcpHost::owns(to) => tcp.send(to, bytes),
            Self::Udp(udp) | Self::Host(udp, _) => udp.send(to, bytes),
            Self::Tunnel(tcp) => tcp.send(to, bytes),
        }
    }

    fn recv(&mut self) -> Option<(PeerId, Vec<u8>)> {
        match self {
            Self::Udp(udp) => udp.recv(),
            Self::Host(udp, tcp) => udp.recv().or_else(|| tcp.recv()),
            Self::Tunnel(tcp) => tcp.recv(),
        }
    }

    fn forget(&mut self, peer: PeerId) {
        match self {
            Self::Host(_, tcp) if TcpHost::owns(peer) => tcp.forget(peer),
            Self::Udp(udp) | Self::Host(udp, _) => udp.forget(peer),
            Self::Tunnel(tcp) => tcp.forget(peer),
        }
    }

    fn advance(&mut self, now_us: u64) {
        match self {
            Self::Udp(udp) => udp.advance(now_us),
            Self::Host(udp, tcp) => {
                udp.advance(now_us);
                tcp.advance(now_us);
            }
            Self::Tunnel(tcp) => tcp.advance(now_us),
        }
    }

    fn tracked_peers(&self) -> usize {
        match self {
            Self::Udp(udp) => udp.tracked_peers(),
            Self::Host(udp, tcp) => udp.tracked_peers() + tcp.tracked_peers(),
            Self::Tunnel(tcp) => tcp.tracked_peers(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// Polls `t` until a datagram comes (real sockets, so for up to 5 s).
    fn wait<T: Transport>(t: &mut T) -> (PeerId, Vec<u8>) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            if let Some(got) = t.recv() {
                return got;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("nothing arrived");
    }

    fn host() -> (TcpHost, SocketAddr) {
        let host = TcpHost::bind(0).unwrap();
        let addr = host.local_addr().unwrap();
        (host, addr)
    }

    /// Sends from `client` until the host hears it: what is sent before the connection is up is lost.
    fn greet(host: &mut TcpHost, client: &mut TcpClient) -> PeerId {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            client.send(TcpClient::SERVER, b"hello").unwrap();
            if let Some((peer, bytes)) = host.recv() {
                assert_eq!(bytes, b"hello");
                while host.recv().is_some() {}
                return peer;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("the host heard nothing");
    }

    #[test]
    fn datagrams_keep_their_borders_both_ways() {
        let (mut host, addr) = host();
        assert!(addr.ip().is_loopback());
        let mut client = TcpClient::connect(&addr.to_string());
        let peer = greet(&mut host, &mut client);
        let big = vec![7u8; MAX_DATAGRAM];
        host.send(peer, &big).unwrap();
        host.send(peer, b"x").unwrap();
        assert_eq!(wait(&mut client), (TcpClient::SERVER, big));
        assert_eq!(wait(&mut client), (TcpClient::SERVER, b"x".to_vec()));
        assert!(matches!(
            host.send(peer, &[0; MAX_DATAGRAM + 1]),
            Err(TransportError::TooLarge(_))
        ));
    }

    /// T08-137: a connection that hangs (a phone that went to another network, a router that forgot it) still looks up to the
    /// system for many minutes. A host is never silent for long, so the client connects anew.
    #[test]
    fn a_client_that_hears_nothing_for_a_while_connects_anew() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut client = TcpClient::connect(&listener.local_addr().unwrap().to_string());
        let mut now = 0;
        // The connections that came until `seconds` of the client's time have passed; the other end says `answer` on each step.
        let mut run = |client: &mut TcpClient, kept: &mut Vec<TcpStream>, seconds: u64, answer| {
            for _ in 0..seconds * 10 {
                now += 100_000;
                client.advance(now);
                client.send(TcpClient::SERVER, b"input").unwrap();
                while client.recv().is_some() {}
                std::thread::sleep(Duration::from_millis(2));
                if let Ok((stream, _)) = listener.accept() {
                    kept.push(stream);
                }
                if answer && let Some(stream) = kept.last_mut() {
                    stream.write_all(&[1, 0, 7]).unwrap();
                }
            }
        };
        let mut kept = Vec::new();
        run(&mut client, &mut kept, 60, true);
        assert_eq!(kept.len(), 1, "a line that works is kept");
        run(&mut client, &mut kept, 4, false);
        assert_eq!(kept.len(), 1, "a short pause is one");
        run(&mut client, &mut kept, 4, false);
        assert_eq!(kept.len(), 2, "a dead one is given up");
        run(&mut client, &mut kept, 60, true);
        assert_eq!(kept.len(), 2, "and the new one is kept");
    }

    #[test]
    fn a_datagram_in_pieces_is_put_together_and_nonsense_closes_the_connection() {
        let (mut host, addr) = host();
        let mut raw = TcpStream::connect(addr).unwrap();
        raw.set_nodelay(true).unwrap();
        for piece in [&[3u8][..], &[0, b'a'][..], &b"bc"[..]] {
            raw.write_all(piece).unwrap();
            std::thread::sleep(Duration::from_millis(5));
            if piece != b"bc" {
                assert!(host.recv().is_none());
            }
        }
        assert_eq!(wait(&mut host).1, b"abc");
        // A web request sent to the tunnel's address: "GE" is no length.
        raw.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
        let start = Instant::now();
        while !host.peers.is_empty() && start.elapsed() < Duration::from_secs(5) {
            assert!(host.recv().is_none());
        }
        assert!(host.peers.is_empty());
    }

    #[test]
    fn a_forgotten_peer_may_speak_again_under_a_new_id() {
        let (mut host, addr) = host();
        let mut client = TcpClient::connect(&addr.to_string());
        let first = greet(&mut host, &mut client);
        host.forget(first);
        assert_ne!(greet(&mut host, &mut client), first);
    }

    #[test]
    fn connections_are_limited_and_silent_ones_dropped() {
        let (mut host, addr) = host();
        let _open: Vec<TcpStream> = (0..MAX_CONNECTIONS + 3)
            .map(|_| TcpStream::connect(addr).unwrap())
            .collect();
        let start = Instant::now();
        while host.peers.len() < MAX_CONNECTIONS && start.elapsed() < Duration::from_secs(5) {
            host.recv();
        }
        host.recv();
        assert_eq!(host.peers.len(), MAX_CONNECTIONS);
        host.advance(SILENT_US);
        host.recv();
        assert!(host.peers.len() <= 3, "only ones taken in just now");
    }

    #[test]
    fn a_client_connects_again_after_the_connection_broke() {
        let (mut host, addr) = host();
        let mut client = TcpClient::connect(&addr.to_string());
        let first = greet(&mut host, &mut client);
        host.peers.clear();
        let start = Instant::now();
        while matches!(client.link, Link::Up(_)) && start.elapsed() < Duration::from_secs(5) {
            client.recv();
        }
        assert!(matches!(client.link, Link::Down { .. }));
        client.advance(RETRY_US);
        assert_ne!(greet(&mut host, &mut client), first);
    }

    #[test]
    fn a_reader_that_stalls_costs_a_bounded_backlog() {
        let (mut host, addr) = host();
        let mut client = TcpClient::connect(&addr.to_string());
        let peer = greet(&mut host, &mut client);
        for _ in 0..20_000 {
            host.send(peer, &[1; MAX_DATAGRAM]).unwrap();
        }
        assert!(host.peers[&peer].output.len() <= MAX_BACKLOG);
        // What does arrive is whole, the backlog included (the host sends the rest of it as it polls).
        let (mut whole, start) = (0, Instant::now());
        while whole < 60 && start.elapsed() < Duration::from_secs(5) {
            // `greet` may have sent more than one: a late one still comes in.
            if let Some((_, bytes)) = host.recv() {
                assert_eq!(bytes, b"hello");
            }
            while let Some((_, bytes)) = client.recv() {
                assert_eq!(bytes, [1; MAX_DATAGRAM]);
                whole += 1;
            }
        }
        assert!(whole >= 60, "{whole}");
    }

    #[test]
    fn a_host_serves_udp_and_tcp_players_side_by_side() {
        let udp = UdpTransport::bind("127.0.0.1:0").unwrap();
        let (tcp, tcp_addr) = host();
        let mut host = Socket::Host(udp, tcp);
        let mut lan = UdpTransport::bind("127.0.0.1:0").unwrap();
        let server = lan.connect_to(host.local_addr().unwrap());
        lan.send(server, b"udp").unwrap();
        let (a, got) = wait(&mut host);
        assert_eq!(got, b"udp");
        let mut far = TcpStream::connect(tcp_addr).unwrap();
        far.write_all(&[3, 0, b't', b'c', b'p']).unwrap();
        let (b, got) = wait(&mut host);
        assert_eq!(got, b"tcp");
        assert!(!TcpHost::owns(a) && TcpHost::owns(b));
        host.send(a, b"to lan").unwrap();
        host.send(b, b"far").unwrap();
        assert_eq!(wait(&mut lan).1, b"to lan");
        let mut back = [0u8; 5];
        far.read_exact(&mut back).unwrap();
        assert_eq!(&back, &[3, 0, b'f', b'a', b'r']);
    }
}
