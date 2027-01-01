//! T08-059: what a hostile or broken peer sends may never panic, hang or exhaust memory (decoders, delta,
//! snapshot reassembly, the host and the client endpoint). Seeded and quick: no clock, no sockets.

use ss2_net::protocol::{Handshake, ProtocolVersion};
use ss2_net::session::{self, Message, PeerId};
use ss2_transport::delta::{self, MAX_BLOB};
use ss2_transport::wire::{
    self, FRAGMENT_PAYLOAD, MAX_EVENT_BYTES, MAX_FRAGMENTS, NO_BASELINE, Wire, WireEvent,
};
use ss2_transport::{
    ClientConfig, ClientEndpoint, HostConfig, HostEndpoint, HostEvent, LoopbackNet,
    LoopbackTransport, Transport,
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
    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}

fn hs() -> Handshake {
    Handshake {
        version: ProtocolVersion::new(1, 0),
        schema_hash: 7,
    }
}

fn valid_messages() -> Vec<Wire> {
    vec![
        Wire::Input {
            frames: vec![(5, vec![1, 2, 3]), (6, vec![9; 20])],
        },
        Wire::InputAck { tick: 9 },
        Wire::Events {
            oldest_seq: 3,
            events: vec![WireEvent {
                seq: 3,
                tick: 4,
                bytes: vec![7; 10],
            }],
        },
        Wire::EventAck { seq: 77 },
        Wire::Snapshot {
            tick: 1,
            acked_input_tick: 2,
            baseline_tick: NO_BASELINE,
            index: 1,
            count: 3,
            moved: false,
            data: vec![9; 100],
        },
        Wire::Ping { client_us: 5 },
        Wire::Pong {
            client_us: 5,
            server_us: 6,
        },
        Wire::SnapshotAck {
            tick: 12,
            recent: 3,
        },
        Wire::Unknown,
    ]
}

/// Random datagrams: some pure noise, some starting with a real tag, some mutated valid ones.
fn hostile_datagram(rng: &mut Rng, valid: &[Vec<u8>]) -> Vec<u8> {
    match rng.below(4) {
        0 => {
            let n = rng.below(1201);
            rng.bytes(n)
        }
        1 => {
            let n = rng.below(1200);
            let mut b = rng.bytes(n + 1);
            b[0] = 0x10 + (rng.next() % 9) as u8;
            b
        }
        2 => {
            let mut b = valid[rng.below(valid.len())].clone();
            for _ in 0..=rng.below(4) {
                let i = rng.below(b.len());
                b[i] = rng.next() as u8;
            }
            b
        }
        _ => {
            let b = &valid[rng.below(valid.len())];
            b[..rng.below(b.len() + 1)].to_vec()
        }
    }
}

#[test]
fn the_wire_decoder_never_panics_and_keeps_its_limits() {
    let valid: Vec<Vec<u8>> = valid_messages().iter().map(wire::encode).collect();
    // Truncated at every length.
    for v in &valid {
        for n in 0..v.len() {
            let _ = wire::decode(&v[..n]);
        }
    }
    let mut rng = Rng(0x1234_5678_9abc_def1);
    for _ in 0..20_000 {
        let d = hostile_datagram(&mut rng, &valid);
        match wire::decode(&d) {
            Ok(Wire::Snapshot {
                index, count, data, ..
            }) => {
                assert!(count > 0 && usize::from(count) <= MAX_FRAGMENTS && index < count);
                assert!(data.len() <= FRAGMENT_PAYLOAD);
            }
            Ok(Wire::Events { events, .. }) => {
                assert!(events.iter().all(|e| e.bytes.len() <= MAX_EVENT_BYTES));
            }
            _ => {}
        }
    }
}

#[test]
fn a_length_prefix_that_lies_is_an_error() {
    // 255 frames promised, none present.
    assert!(wire::decode(&[0x10, 255]).is_err());
    // A blob longer than the rest.
    assert!(wire::decode(&[0x10, 1, 0, 0, 0, 0, 0xff, 0xff, 1]).is_err());
    // An event with a huge blob, a snapshot fragment over the fragment size.
    let big = wire::encode(&Wire::Snapshot {
        tick: 1,
        acked_input_tick: 0,
        baseline_tick: NO_BASELINE,
        index: 0,
        count: 1,
        moved: false,
        data: vec![0; FRAGMENT_PAYLOAD + 1],
    });
    assert!(wire::decode(&big).is_err());
    let big = wire::encode(&Wire::Events {
        oldest_seq: 1,
        events: vec![WireEvent {
            seq: 1,
            tick: 0,
            bytes: vec![0; MAX_EVENT_BYTES + 1],
        }],
    });
    assert!(wire::decode(&big).is_err());
}

#[test]
fn the_delta_decoder_is_bounded_and_never_panics() {
    let mut rng = Rng(0xfeed_beef_1357_9bdf);
    let base: Vec<u8> = (0..3000u32).map(|i| (i % 7) as u8).collect();
    // A few bytes may claim the largest blob; the result is still within MAX_BLOB.
    let claim = [0xc0, 0xc4, 0x3e, 0xff, 0xff, 0x7f, 0x00];
    if let Some(out) = delta::apply_delta(&base, &claim) {
        assert!(out.len() <= MAX_BLOB);
    }
    // Claims beyond MAX_BLOB, varints that never end, runs that overshoot.
    assert_eq!(delta::apply_delta(&base, &[0xff; 20]), None);
    assert_eq!(
        delta::apply_delta(&base, &[0x80, 0x80, 0x80, 0x80, 0x10, 0, 0]),
        None
    );
    assert_eq!(delta::apply_delta(&base, &[10, 0xff, 0xff, 0x7f, 0]), None);
    let new: Vec<u8> = (0..3000u32).map(|i| (i % 5) as u8).collect();
    let good = delta::encode_delta(&base, &new);
    for n in 0..good.len() {
        let _ = delta::apply_delta(&base, &good[..n]);
    }
    for _ in 0..20_000 {
        let mut d = match rng.below(3) {
            0 => {
                let n = rng.below(64);
                rng.bytes(n)
            }
            1 => good.clone(),
            _ => {
                let n = rng.below(16);
                let mut v = rng.bytes(n);
                v.insert(0, 0xff);
                v
            }
        };
        if !d.is_empty() {
            for _ in 0..rng.below(4) {
                let i = rng.below(d.len());
                d[i] = rng.next() as u8;
            }
        }
        if let Some(out) = delta::apply_delta(&base, &d) {
            assert!(out.len() <= MAX_BLOB);
        }
    }
}

/// A "client" that is only a node on the loopback: it joins the host by hand and then sends what it likes.
struct Rogue {
    t: LoopbackTransport,
    host: PeerId,
}

fn host_with_rogue() -> (HostEndpoint<LoopbackTransport>, Rogue, LoopbackNet) {
    let net = LoopbackNet::new();
    let (ht, rt) = (net.node(), net.node());
    let host_id = ht.peer_id();
    let host = HostEndpoint::new(ht, HostConfig::new(hs()));
    let mut rogue = Rogue {
        t: rt,
        host: host_id,
    };
    let hello = Message::Hello {
        handshake: hs(),
        mod_hash: 0,
        name: "Rogue".into(),
        password: Vec::new(),
        token: vec![7; 16],
    };
    rogue.t.send(rogue.host, &session::encode(&hello)).unwrap();
    (host, rogue, net)
}

#[test]
fn a_host_survives_a_flood_of_hostile_datagrams_from_a_joined_client_and_strangers() {
    let (mut host, mut rogue, net) = host_with_rogue();
    let mut now = 0u64;
    let mut joined = false;
    now += 16_667;
    for e in host.poll(now) {
        joined |= matches!(e, HostEvent::Joined { .. });
    }
    assert!(joined, "the rogue joined by hand");
    let stranger = net.node();
    let mut stranger_t = stranger;
    let valid: Vec<Vec<u8>> = valid_messages().iter().map(wire::encode).collect();
    let mut rng = Rng(0x0bad_cafe_1234_5678);
    let mut inputs = 0usize;
    for round in 0..300u32 {
        for _ in 0..40 {
            let d = hostile_datagram(&mut rng, &valid);
            let _ = rogue.t.send(rogue.host, &d);
            let d = hostile_datagram(&mut rng, &valid);
            let _ = stranger_t.send(rogue.host, &d);
        }
        // Inputs for absurd ticks.
        for tick in [0, 1, u32::MAX, u32::MAX - 1, 1 << 31, round] {
            let d = wire::encode(&Wire::Input {
                frames: vec![(tick, vec![0; 20])],
            });
            let _ = rogue.t.send(rogue.host, &d);
        }
        now += 16_667;
        host.set_tick(round);
        for e in host.poll(now) {
            if matches!(e, HostEvent::Input { .. }) {
                inputs += 1;
            }
        }
        host.send_event(&[1, 2, 3]);
        host.send_snapshot(1, round, 0, &[round as u8; 3000]);
        host.flush(now);
        // The rogue's inbox must not be allowed to grow without bound by what the host answers.
        while rogue.t.recv().is_some() {}
        while stranger_t.recv().is_some() {}
    }
    // Inputs are limited per tick whatever was sent (rate limit and look-ahead window).
    assert!(inputs < 300 * 8, "{inputs}");
    assert_eq!(host.client_count(), 1);
}

#[test]
fn a_client_that_joins_and_sends_nothing_does_not_stop_the_host() {
    let net = LoopbackNet::new();
    let (ht, ct) = (net.node(), net.node());
    let server = ht.peer_id();
    let mut host = HostEndpoint::new(ht, HostConfig::new(hs()));
    let mut client = ClientEndpoint::connect(ct, server, ClientConfig::new(hs(), "Quiet"), 0);
    let mut now = 0;
    for tick in 0..200u32 {
        now += 16_667;
        host.set_tick(tick);
        let _ = host.poll(now);
        let _ = client.poll(now);
        host.send_snapshot(1, tick, 0, &[1; 100]);
        host.flush(now);
        client.flush(now);
    }
    assert_eq!(host.client_count(), 1);
}

#[test]
fn a_client_survives_a_hostile_host() {
    let net = LoopbackNet::new();
    let (ht, ct) = (net.node(), net.node());
    let server = ht.peer_id();
    let mut fake_host = ht;
    let mut client = ClientEndpoint::connect(ct, server, ClientConfig::new(hs(), "Sam"), 0);
    // Let it join: the fake host answers its hello with a welcome.
    let welcome = session::encode(&Message::Welcome {
        handshake: hs(),
        mod_hash: 0,
        slot: 0,
        tick_hz: 60,
        server_tick: 0,
    });
    let mut now = 16_667;
    let _ = client.poll(now);
    let _ = fake_host.send(PeerId(1), &welcome);
    now += 16_667;
    let _ = client.poll(now);
    assert!(client.is_connected());

    let valid: Vec<Vec<u8>> = valid_messages().iter().map(wire::encode).collect();
    let mut rng = Rng(0x5eed_5eed_aaaa_5555);
    let mut snapshots = 0usize;
    for round in 0..400u32 {
        for _ in 0..40 {
            let d = hostile_datagram(&mut rng, &valid);
            let _ = fake_host.send(PeerId(1), &d);
        }
        // Fragments of many snapshots, each claiming the most fragments, to fill the reassembly tables.
        for k in 0..6u32 {
            let d = wire::encode(&Wire::Snapshot {
                tick: round * 10 + k,
                acked_input_tick: u32::MAX,
                baseline_tick: if k % 2 == 0 { NO_BASELINE } else { 3 },
                index: (rng.below(MAX_FRAGMENTS)) as u16,
                count: MAX_FRAGMENTS as u16,
                moved: k % 3 == 0,
                data: vec![0xaa; FRAGMENT_PAYLOAD],
            });
            let _ = fake_host.send(PeerId(1), &d);
        }
        // Events with the sequence numbers at the ends of the range.
        for seq in [0, 1, u64::MAX, u64::MAX - 1, 1 << 63] {
            let d = wire::encode(&Wire::Events {
                oldest_seq: seq,
                events: vec![WireEvent {
                    seq,
                    tick: u32::MAX,
                    bytes: vec![1; 8],
                }],
            });
            let _ = fake_host.send(PeerId(1), &d);
        }
        let d = wire::encode(&Wire::Pong {
            client_us: rng.next(),
            server_us: rng.next(),
        });
        let _ = fake_host.send(PeerId(1), &d);
        now += 16_667;
        for e in client.poll(now) {
            if matches!(e, ss2_transport::ClientEvent::Snapshot { .. }) {
                snapshots += 1;
            }
        }
        let _ = client.server_time_us(now);
        let _ = client.rtt_us();
        client.send_input(round + 1, &[0; 20]);
        client.flush(now);
        while fake_host.recv().is_some() {}
    }
    // Only completed snapshots are handed on, and none of these ever completes (one index per tick).
    assert_eq!(snapshots, 0);
}

#[test]
fn a_flood_in_one_poll_still_ends() {
    let net = LoopbackNet::new();
    let (ht, ct) = (net.node(), net.node());
    let server = ht.peer_id();
    let mut fake_host = ht;
    let mut client = ClientEndpoint::connect(ct, server, ClientConfig::new(hs(), "Sam"), 0);
    for _ in 0..20_000 {
        let _ = fake_host.send(PeerId(1), &wire::encode(&Wire::Ping { client_us: 1 }));
    }
    let _ = client.poll(1);
    let _ = client.poll(2);
}

// ---- T08-082 --------------------------------------------------------------------------------------------------

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use ss2_transport::{ClientEvent, TransportError};

/// A loopback node that notes which peers the endpoint told it to forget.
struct Forgetful {
    inner: LoopbackTransport,
    known: Rc<RefCell<BTreeSet<PeerId>>>,
}

impl Transport for Forgetful {
    fn send(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), TransportError> {
        self.inner.send(to, bytes)
    }
    fn recv(&mut self) -> Option<(PeerId, Vec<u8>)> {
        let got = self.inner.recv()?;
        self.known.borrow_mut().insert(got.0);
        Some(got)
    }
    fn forget(&mut self, peer: PeerId) {
        self.known.borrow_mut().remove(&peer);
    }
}

fn hello(name: &str, token: u8, handshake: Handshake) -> Vec<u8> {
    session::encode(&Message::Hello {
        handshake,
        mod_hash: 0,
        name: name.into(),
        password: Vec::new(),
        token: vec![token; 16],
    })
}

#[test]
fn refused_and_nonsense_strangers_do_not_fill_the_address_table() {
    let net = LoopbackNet::new();
    let ht = net.node();
    let server = ht.peer_id();
    let known = Rc::new(RefCell::new(BTreeSet::new()));
    let mut host = HostEndpoint::new(
        Forgetful {
            inner: ht,
            known: known.clone(),
        },
        HostConfig::new(hs()),
    );
    let other_build = Handshake {
        version: ProtocolVersion::new(9, 0),
        schema_hash: 1,
    };
    let leave = session::encode(&Message::Disconnect(session::DisconnectReason::Quit));
    for i in 0..3000u32 {
        let mut stranger = net.node();
        let datagram = match i % 3 {
            0 => hello("Old", 1, other_build),
            1 => leave.clone(),
            _ => session::encode(&Message::Refused(session::RefuseReason::Banned)),
        };
        stranger.send(server, &datagram).unwrap();
        host.poll(u64::from(i) * 1000 + 1);
    }
    assert!(known.borrow().len() <= 256, "{}", known.borrow().len());
}

#[test]
fn hellos_while_a_seat_is_held_do_not_lock_its_owner_out() {
    let net = LoopbackNet::new();
    let ht = net.node();
    let server = ht.peer_id();
    let mut config = HostConfig::new(hs());
    config.max_players = 2;
    config.idle_timeout_us = 1_000_000;
    let mut host = HostEndpoint::new(ht, config);
    let mut owner = net.node();
    owner.send(server, &hello("Ann", 7, hs())).unwrap();
    host.poll(1);
    host.poll(2_000_000);
    assert_eq!(host.stats().held_seats, 1);
    // Others knock while the only seat is held.
    for i in 0..40u8 {
        let mut other = net.node();
        other.send(server, &hello("Bob", i + 8, hs())).unwrap();
        host.poll(2_000_001 + u64::from(i));
    }
    owner.send(server, &hello("Ann", 7, hs())).unwrap();
    let events = host.poll(3_000_000);
    assert!(
        events.contains(&HostEvent::Rejoined { slot: 1 }),
        "{events:?}"
    );
}

/// A host that is only a loopback node, and a client it has admitted.
fn admitted_client() -> (LoopbackTransport, ClientEndpoint<LoopbackTransport>, PeerId) {
    let net = LoopbackNet::new();
    let (mut fake, ct) = (net.node(), net.node());
    let (server, client_id) = (fake.peer_id(), ct.peer_id());
    let mut client = ClientEndpoint::connect(ct, server, ClientConfig::new(hs(), "Sam"), 0);
    let welcome = Message::Welcome {
        handshake: hs(),
        mod_hash: 0,
        slot: u8::MAX,
        tick_hz: u32::MAX,
        server_tick: u64::MAX,
    };
    fake.send(client_id, &session::encode(&welcome)).unwrap();
    client.poll(1);
    assert!(client.is_connected());
    (fake, client, client_id)
}

fn whole(tick: u32) -> Vec<u8> {
    wire::encode(&Wire::Snapshot {
        tick,
        acked_input_tick: 0,
        baseline_tick: NO_BASELINE,
        index: 0,
        count: 1,
        moved: false,
        data: vec![1, 2, 3],
    })
}

fn snapshot_ticks(events: &[ClientEvent]) -> Vec<u32> {
    events
        .iter()
        .filter_map(|e| match e {
            ClientEvent::Snapshot { tick, .. } => Some(*tick),
            _ => None,
        })
        .collect()
}

#[test]
fn a_snapshot_tick_out_of_reach_does_not_stop_the_stream() {
    let (mut fake, mut client, to) = admitted_client();
    fake.send(to, &whole(u32::MAX)).unwrap();
    fake.send(to, &whole(100)).unwrap();
    fake.send(to, &whole(1 << 30)).unwrap();
    fake.send(to, &whole(101)).unwrap();
    assert_eq!(snapshot_ticks(&client.poll(2)), [100, 101]);
}

#[test]
fn an_absurd_event_number_does_not_end_the_events() {
    let (mut fake, mut client, to) = admitted_client();
    let events = |oldest_seq, seq| {
        wire::encode(&Wire::Events {
            oldest_seq,
            events: vec![WireEvent {
                seq,
                tick: 1,
                bytes: vec![5],
            }],
        })
    };
    fake.send(to, &events(u64::MAX, u64::MAX)).unwrap();
    fake.send(to, &events(1, 1)).unwrap();
    let got = client.poll(2);
    assert!(
        got.contains(&ClientEvent::Event {
            tick: 1,
            bytes: vec![5]
        }),
        "{got:?}"
    );
}

#[test]
fn an_event_ack_past_what_was_sent_does_not_end_a_clients_events() {
    let net = LoopbackNet::new();
    let (ht, mut raw) = (net.node(), net.node());
    let server = ht.peer_id();
    let mut host = HostEndpoint::new(ht, HostConfig::new(hs()));
    raw.send(server, &hello("Sam", 1, hs())).unwrap();
    host.poll(1);
    raw.send(server, &wire::encode(&Wire::EventAck { seq: u64::MAX }))
        .unwrap();
    host.poll(2);
    while raw.recv().is_some() {}
    host.send_event(&[9]);
    host.flush(3);
    let sent = std::iter::from_fn(|| raw.recv()).any(
        |(_, b)| matches!(wire::decode(&b), Ok(Wire::Events { events, .. }) if !events.is_empty()),
    );
    assert!(sent);
}
