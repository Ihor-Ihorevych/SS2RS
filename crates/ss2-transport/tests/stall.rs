//! A client that stalled past the host's idle timeout is told "unknown peer" and rejoins at once.

use ss2_net::protocol::{Handshake, ProtocolVersion};
use ss2_net::session::PeerId;
use ss2_transport::wire::{self, Wire};
use ss2_transport::{
    ClientConfig, ClientEndpoint, ClientEvent, HostConfig, HostEndpoint, HostEvent, LoopbackNet,
    LoopbackTransport, Transport,
};

const STEP: u64 = 16_667;

fn hs() -> Handshake {
    Handshake {
        version: ProtocolVersion::new(1, 0),
        schema_hash: 7,
    }
}

struct Rig {
    host: HostEndpoint<LoopbackTransport>,
    client: ClientEndpoint<LoopbackTransport>,
    stranger: LoopbackTransport,
    server: PeerId,
    now: u64,
    host_events: Vec<HostEvent>,
    client_events: Vec<ClientEvent>,
}

fn rig() -> Rig {
    let net = LoopbackNet::new();
    let (ht, ct, st) = (net.node(), net.node(), net.node());
    let server = ht.peer_id();
    let mut r = Rig {
        host: HostEndpoint::new(ht, HostConfig::new(hs())),
        client: ClientEndpoint::connect(ct, server, ClientConfig::new(hs(), "Sam"), 0),
        stranger: st,
        server,
        now: 0,
        host_events: Vec::new(),
        client_events: Vec::new(),
    };
    for _ in 0..30 {
        r.step();
    }
    assert!(r.client.is_connected());
    r
}

impl Rig {
    fn step(&mut self) {
        self.now += STEP;
        self.host_events.extend(self.host.poll(self.now));
        self.client_events.extend(self.client.poll(self.now));
        self.client.send_input(1, &[1, 2, 3]);
        self.host.flush(self.now);
        self.client.flush(self.now);
    }

    /// The client does not run for `us`; the host does.
    fn host_only(&mut self, us: u64) {
        let end = self.now + us;
        while self.now < end {
            self.now += 250_000;
            self.host_events.extend(self.host.poll(self.now));
        }
    }

    fn stranger_got(&mut self) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        while let Some((_, b)) = self.stranger.recv() {
            out.push(b);
        }
        out
    }
}

#[test]
fn a_client_that_stopped_for_15_s_gets_its_slot_back_within_a_second() {
    let mut r = rig();
    r.host_events.clear();
    r.host_only(15_000_000);
    assert!(
        !r.host_events
            .iter()
            .any(|e| matches!(e, HostEvent::Left { .. })),
        "the seat is held"
    );
    r.client_events.clear();
    let resumed = r.now;
    while r.now - resumed < 1_000_000 && !r.host_events.contains(&HostEvent::Rejoined { slot: 1 }) {
        r.step();
    }
    assert!(
        r.host_events.contains(&HostEvent::Rejoined { slot: 1 }),
        "{:?} {:?}",
        r.host_events,
        r.client_events
    );
    for _ in 0..30 {
        r.step();
    }
    assert!(r.client.is_connected());
    assert!(
        r.client_events
            .contains(&ClientEvent::Connected { slot: 1 })
    );
    assert!(
        !r.host_events
            .iter()
            .any(|e| matches!(e, HostEvent::Joined { .. } | HostEvent::Left { .. }))
    );
}

#[test]
fn a_stranger_gets_a_one_byte_reply_no_seat_and_at_most_a_few_per_second() {
    let mut r = rig();
    let datagram = wire::encode(&Wire::Ping { client_us: 1 });
    let trigger_len = datagram.len();
    let mut replies = Vec::new();
    // 100 datagrams within one second.
    for _ in 0..100 {
        r.now += 10_000;
        let _ = r.stranger.send(r.server, &datagram);
        r.host_events.extend(r.host.poll(r.now));
        replies.extend(r.stranger_got());
    }
    assert_eq!(r.host.client_count(), 1, "no seat for a stranger");
    assert!(!replies.is_empty());
    assert!(replies.len() <= 5, "rate limited: {}", replies.len());
    for b in &replies {
        assert_eq!(wire::decode(b), Ok(Wire::Unknown));
        assert!(b.len() < trigger_len, "never larger than the trigger");
    }
    // Later it is told again.
    r.now += 3_000_000;
    let _ = r.stranger.send(r.server, &datagram);
    r.host_events.extend(r.host.poll(r.now));
    assert_eq!(r.stranger_got().len(), 1);
}

#[test]
fn a_datagram_no_larger_than_the_reply_gets_no_reply() {
    let mut r = rig();
    let _ = r.stranger.send(r.server, &[0x15]);
    r.host_events.extend(r.host.poll(r.now + 1000));
    assert!(r.stranger_got().is_empty());
}

#[test]
fn an_unknown_reply_to_nobody_is_ignored_and_junk_gets_nothing() {
    let mut r = rig();
    let _ = r.stranger.send(r.server, &wire::encode(&Wire::Unknown));
    let _ = r.stranger.send(r.server, &[0x7f, 1, 2, 3, 4]);
    r.host_events.extend(r.host.poll(r.now + 1000));
    assert!(r.stranger_got().is_empty());
    assert_eq!(r.host.client_count(), 1);
}
