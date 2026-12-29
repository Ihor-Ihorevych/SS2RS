//! A client that stalled past the host's idle timeout is told "unknown peer" and rejoins at once.

use std::cell::Cell;
use std::rc::Rc;

use ss2_net::protocol::{Handshake, ProtocolVersion};
use ss2_net::session::PeerId;
use ss2_transport::wire::{self, Wire};
use ss2_transport::{
    ClientConfig, ClientEndpoint, ClientEvent, HostConfig, HostEndpoint, HostEvent, LoopbackNet,
    LoopbackTransport, Transport, TransportError,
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

// ---- T08-114: what makes the others drawn later -----------------------------------------------------------------

/// A line that holds up what is on it while its flag is set, and then delivers all of it.
struct Slow {
    inner: LoopbackTransport,
    held: Rc<Cell<bool>>,
}

impl Transport for Slow {
    fn send(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), TransportError> {
        self.inner.send(to, bytes)
    }
    fn recv(&mut self) -> Option<(PeerId, Vec<u8>)> {
        if self.held.get() {
            None
        } else {
            self.inner.recv()
        }
    }
    fn forget(&mut self, peer: PeerId) {
        self.inner.forget(peer);
    }
}

/// What stands still for a second in a stream of a snapshot every second tick.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Still {
    Line,
    Host,
    Client,
}

/// The delay before the second, and the longest within three seconds after it (milliseconds).
fn delay_around(what: Still) -> (u64, u64) {
    let net = LoopbackNet::new();
    let (ht, ct) = (net.node(), net.node());
    let server = ht.peer_id();
    let held = Rc::new(Cell::new(false));
    let line = Slow {
        inner: ct,
        held: held.clone(),
    };
    let mut host = HostEndpoint::new(ht, HostConfig::new(hs()));
    let mut client = ClientEndpoint::connect(line, server, ClientConfig::new(hs(), "Sam"), 0);
    let (mut now, mut tick) = (0, 0u32);
    let (mut before, mut worst) = (0, 0);
    for step in 0..(3 * 60 + 60 + 3 * 60) {
        now += STEP;
        let still = (180..240).contains(&step);
        held.set(still && what == Still::Line);
        if !(still && what == Still::Host) {
            host.poll(now);
            tick += 1;
            if tick.is_multiple_of(2) {
                host.send_snapshot(1, tick, 0, &tick.to_le_bytes());
            }
            host.flush(now);
        }
        if !(still && what == Still::Client) {
            client.poll(now);
            client.flush(now);
        }
        let delay = client.interpolation_delay_us() / 1000;
        if step < 180 {
            before = delay;
        } else {
            worst = worst.max(delay);
        }
    }
    (before, worst)
}

#[test]
fn only_a_line_that_holds_things_up_makes_the_others_drawn_later() {
    for what in [Still::Line, Still::Host, Still::Client] {
        let (before, worst) = delay_around(what);
        println!("{what:?}: {before} ms, then at most {worst} ms");
        if what == Still::Line {
            assert!(worst > before + 80, "{what:?}: {before} -> {worst}");
        } else {
            assert!(worst <= before + 20, "{what:?}: {before} -> {worst}");
        }
    }
}

/// Loses the next `left` datagrams.
struct Loses {
    inner: LoopbackTransport,
    left: Rc<Cell<u32>>,
}

impl Transport for Loses {
    fn send(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), TransportError> {
        if self.left.get() > 0 {
            self.left.set(self.left.get() - 1);
            return Ok(());
        }
        self.inner.send(to, bytes)
    }

    fn recv(&mut self) -> Option<(PeerId, Vec<u8>)> {
        self.inner.recv()
    }

    fn forget(&mut self, peer: PeerId) {
        self.inner.forget(peer);
    }
}

/// T08-114: who leaves is gone at once, although the line loses what he said last; and so is a host.
#[test]
fn a_goodbye_that_is_lost_is_said_again() {
    for host_leaves in [false, true] {
        let net = LoopbackNet::new();
        let (ht, ct) = (net.node(), net.node());
        let server = ht.peer_id();
        let (host_loses, client_loses) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let lossy = |inner, left: &Rc<Cell<u32>>| Loses {
            inner,
            left: left.clone(),
        };
        let mut host = HostEndpoint::new(lossy(ht, &host_loses), HostConfig::new(hs()));
        let config = ClientConfig::new(hs(), "Sam");
        let mut client = ClientEndpoint::connect(lossy(ct, &client_loses), server, config, 0);
        let mut now = 0;
        while now < 1_000_000 {
            now += STEP;
            host.poll(now);
            client.poll(now);
            host.flush(now);
            client.flush(now);
        }
        assert!(client.is_connected());
        if host_leaves {
            host_loses.set(2);
            host.shutdown();
            let told = client.poll(now + STEP);
            let gone = |e: &ClientEvent| matches!(e, ClientEvent::Disconnected { .. });
            assert!(told.iter().any(gone), "{told:?}");
        } else {
            client_loses.set(2);
            client.disconnect();
            let told = host.poll(now + STEP);
            let gone = |e: &HostEvent| matches!(e, HostEvent::Left { slot: 1, .. });
            assert_eq!(told.iter().filter(|e| gone(e)).count(), 1, "{told:?}");
        }
    }
}

/// T08-114: a line that is dead one way only: the host hears a client all the while that hears nothing and gives him up.
/// Its hello is a return, or it would not be told what it missed.
#[test]
fn a_client_that_only_could_not_hear_is_back_too() {
    let net = LoopbackNet::new();
    let (ht, ct) = (net.node(), net.node());
    let server = ht.peer_id();
    let loses = Rc::new(Cell::new(0));
    let transport = Loses {
        inner: ht,
        left: loses.clone(),
    };
    let mut host = HostEndpoint::new(transport, HostConfig::new(hs()));
    let config = ClientConfig::new(hs(), "Sam");
    let mut client = ClientEndpoint::connect(ct, server, config, 0);
    let mut now = 0;
    let mut told = Vec::new();
    let mut run = |host: &mut HostEndpoint<_>, until: u64| {
        let mut heard = Vec::new();
        while now < until {
            now += STEP;
            heard.extend(host.poll(now));
            let tick = u32::try_from(now / STEP).unwrap();
            host.set_tick(tick);
            if tick.is_multiple_of(3) {
                host.send_snapshot(1, tick, 0, &[7; 40]);
            }
            told.extend(client.poll(now));
            client.send_input(tick, &[1, 2, 3]);
            host.flush(now);
            client.flush(now);
        }
        let back = |e: &&HostEvent| matches!(e, HostEvent::Rejoined { slot: 1 });
        let gone = |e: &HostEvent| matches!(e, HostEvent::Left { .. });
        assert!(!heard.iter().any(gone), "{heard:?}");
        heard.iter().filter(back).count()
    };
    assert_eq!(run(&mut host, 2_000_000), 0);
    loses.set(u32::MAX);
    run(&mut host, 13_500_000);
    loses.set(0);
    assert!(run(&mut host, 20_000_000) >= 1);
    assert!(
        told.contains(&ClientEvent::Reconnecting),
        "{:?}",
        told.len()
    );
    assert!(client.is_connected());
}

/// A client's end of the network that can move to another address in the middle of the game, as a phone does that goes from Wi-Fi to
/// mobile data, or anybody whose router gives the connection another port.
struct Roaming {
    old: LoopbackTransport,
    new: LoopbackTransport,
    moved: Rc<Cell<bool>>,
}

impl Roaming {
    fn end(&mut self) -> &mut LoopbackTransport {
        if self.moved.get() {
            &mut self.new
        } else {
            &mut self.old
        }
    }
}

impl Transport for Roaming {
    fn send(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), TransportError> {
        self.end().send(to, bytes)
    }
    fn recv(&mut self) -> Option<(PeerId, Vec<u8>)> {
        self.end().recv()
    }
    fn forget(&mut self, peer: PeerId) {
        self.end().forget(peer);
    }
}

/// T08-136: whoever moves to another address in the middle of the game is back on his seat at once: his token says who he is.
#[test]
fn a_client_whose_address_changes_is_back_on_its_seat_at_once() {
    let net = LoopbackNet::new();
    let (ht, old, new) = (net.node(), net.node(), net.node());
    let server = ht.peer_id();
    let moved = Rc::new(Cell::new(false));
    let end = Roaming {
        old,
        new,
        moved: moved.clone(),
    };
    let mut host = HostEndpoint::new(ht, HostConfig::new(hs()));
    let mut client = ClientEndpoint::connect(end, server, ClientConfig::new(hs(), "Sam"), 0);
    let (mut now, mut tick) = (0, 0);
    let (mut host_events, mut client_events) = (Vec::new(), Vec::new());
    let mut run = |steps: u32, host_events: &mut Vec<_>, client_events: &mut Vec<_>| {
        for _ in 0..steps {
            now += STEP;
            tick += 1;
            host_events.extend(host.poll(now));
            client_events.extend(client.poll(now));
            host.send_event(b"level");
            host.send_snapshot(1, tick, 0, &[7; 500]);
            client.send_input(tick, &[1, 2, 3]);
            host.flush(now);
            client.flush(now);
        }
        now
    };
    run(120, &mut host_events, &mut client_events);
    moved.set(true);
    host_events.clear();
    client_events.clear();
    let start = run(0, &mut host_events, &mut client_events);
    let mut back = start;
    while !host_events.contains(&HostEvent::Rejoined { slot: 1 }) && back - start < 30_000_000 {
        back = run(1, &mut host_events, &mut client_events);
    }
    println!("back after {} ms", (back - start) / 1000);
    run(60, &mut host_events, &mut client_events);
    let told: Vec<_> = client_events
        .iter()
        .filter(|e| !matches!(e, ClientEvent::Snapshot { .. } | ClientEvent::Event { .. }))
        .collect();
    println!("client: {told:?}");
    let told: Vec<_> = host_events
        .iter()
        .filter(|e| !matches!(e, HostEvent::Input { .. } | HostEvent::LateInput { .. }))
        .collect();
    println!("host: {told:?}");
    assert_eq!(told, [&HostEvent::Rejoined { slot: 1 }]);
    assert!(back - start < 1_000_000, "{} us", back - start);
    assert!(client_events.contains(&ClientEvent::Connected { slot: 1 }));
    let news = client_events.iter();
    assert!(
        news.filter(|e| matches!(e, ClientEvent::Snapshot { .. }))
            .count()
            > 30
    );
}

/// T08-136: the name alone moves nobody: a stranger who says he is Sam, with a token of his own, is told that Sam is here.
#[test]
fn a_stranger_with_the_name_of_a_player_does_not_get_his_seat() {
    let net = LoopbackNet::new();
    let (ht, a, b) = (net.node(), net.node(), net.node());
    let server = ht.peer_id();
    let mut host = HostEndpoint::new(ht, HostConfig::new(hs()));
    let config = || ClientConfig::new(hs(), "Sam");
    let mut sam = ClientEndpoint::connect(a, server, config(), 0);
    let mut other = None;
    let mut b = Some(b);
    let (mut host_events, mut other_events) = (Vec::new(), Vec::new());
    for tick in 0..600 {
        let now = u64::from(tick) * STEP;
        if tick == 60 {
            host_events.clear();
            other = Some(ClientEndpoint::connect(
                b.take().unwrap(),
                server,
                config(),
                now,
            ));
        }
        host_events.extend(host.poll(now));
        sam.poll(now);
        sam.send_input(tick, &[1]);
        host.flush(now);
        sam.flush(now);
        if let Some(other) = &mut other {
            other_events.extend(other.poll(now));
            other.flush(now);
        }
    }
    host_events.retain(|e| !matches!(e, HostEvent::Input { .. }));
    assert_eq!(host_events, []);
    assert!(sam.is_connected());
    assert_eq!(host.client_count(), 1);
    println!("{other_events:?}");
    assert!(!other_events.contains(&ClientEvent::Connected { slot: 1 }));
}
