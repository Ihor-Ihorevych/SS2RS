//! T08-082: broken, cut and noisy datagrams into the session and discovery decoders and their users: no panic, no
//! growth without bound. Seeded and quick: no clock, no sockets.

use std::net::SocketAddr;

use ss2_net::discovery::{
    Announcer, MAX_SERVERS, MAX_TRACKED_SOURCES, RateLimit, Scanner, ServerInfo, encode_info,
};
use ss2_net::protocol::{Handshake, ProtocolVersion};
use ss2_net::session::{
    self, ClientConfig, MAX_TRACKED_PEERS, Message, PeerId, ServerConfig, SessionClient,
    SessionServer,
};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn spoil(&mut self, good: &[u8]) -> Vec<u8> {
        let mut b = good.to_vec();
        for _ in 0..=self.below(4) {
            let at = self.below(b.len());
            b[at] = if self.below(2) == 0 {
                0xff
            } else {
                self.next() as u8
            };
        }
        if self.below(3) == 0 {
            b.truncate(self.below(b.len() + 1));
        }
        b
    }
}

fn hs() -> Handshake {
    Handshake {
        version: ProtocolVersion::new(1, 0),
        schema_hash: 7,
    }
}

#[test]
fn broken_session_messages_harm_neither_side() {
    let mut server = SessionServer::new(ServerConfig::new(hs()));
    let mut client = SessionClient::new(ClientConfig::new(hs(), "Sam"));
    let hello = client.start(0).remove(0);
    let welcome = server.handle(PeerId(1), hello.clone(), 0).remove(0).message;
    let good: Vec<Vec<u8>> = [hello, welcome, Message::Keepalive(3)]
        .iter()
        .map(session::encode)
        .collect();
    let mut rng = Rng(0x9e37_79b9_1234_5678);
    for i in 0..30_000u64 {
        let which = rng.below(good.len());
        if let Ok(msg) = session::decode(&rng.spoil(&good[which])) {
            server.handle(PeerId(rng.next() % 5000), msg.clone(), i);
            client.handle(msg, i);
        }
        if i % 100 == 0 {
            server.tick(i, i);
            client.tick(i);
            server.take_events();
            client.take_events();
        }
    }
    assert!(server.connected() <= 8);
    assert!(server.tracked_failures() <= MAX_TRACKED_PEERS);
}

#[test]
fn broken_discovery_datagrams_are_dropped_and_the_tables_stay_small() {
    let info = ServerInfo {
        name: "Ann".into(),
        map: "1_1_jungle".into(),
        mode: "coop".into(),
        players: 1,
        max_players: 4,
        port: 25600,
        protocol: ProtocolVersion::new(1, 0),
        schema_hash: 7,
        mods_hash: 0,
        password: false,
    };
    let mut announcer = Announcer::new(info.clone(), RateLimit::default());
    let mut scanner = Scanner::new(hs());
    let query = scanner.start(0, 42, u64::MAX);
    let reply = encode_info(42, &info).unwrap();
    let mut rng = Rng(0x0123_4567_89ab_cdef);
    for i in 0..30_000u64 {
        let from = SocketAddr::from((
            rng.next().to_le_bytes()[..4]
                .try_into()
                .map(|a: [u8; 4]| a)
                .unwrap(),
            1,
        ));
        announcer.handle(i, from, &rng.spoil(&query));
        let _ = scanner.on_datagram(i, from, &rng.spoil(&reply));
        let _ = scanner.on_datagram(i, from, &reply);
    }
    assert!(announcer.tracked_sources() <= MAX_TRACKED_SOURCES);
    assert!(scanner.list().len() <= MAX_SERVERS);
}
