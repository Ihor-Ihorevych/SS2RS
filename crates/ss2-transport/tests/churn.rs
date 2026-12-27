//! A host that runs for days (T08-029b): guests join, play, leave with and without a goodbye, come back under the same name,
//! are refused or thrown out, and strangers send what they like, thousands of times over a stretch of virtual hours. What the
//! host keeps (`HostEndpoint::sizes`, which counts the host's own tables, the session's, the seat keeper's and the
//! addresses the transport remembers) must stay within a bound that does not depend on how many came, and be empty
//! when they are gone.
//!
//! Time is virtual (50 ms a step) and the network is a model of UDP that keeps an address table the way `UdpTransport` does
//! (a new address gets a peer id when its first datagram arrives, a forgotten one is gone), so this runs in seconds and the same
//! seed gives the same run.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use ss2_net::protocol::{Handshake, ProtocolVersion};
use ss2_net::session::PeerId;
use ss2_transport::{
    ClientConfig, ClientEndpoint, ClientEvent, HostConfig, HostEndpoint, HostEvent, Transport,
    TransportError,
};

const STEP_US: u64 = 50_000;
const SECOND: u64 = 1_000_000;
/// What `UdpTransport` remembers at most.
const MAX_ADDRESSES: usize = 4096;
/// What a socket buffer holds before the system drops datagrams.
const INBOX: usize = 256;
const PASSWORD: &[u8] = b"open sesame";

fn hs() -> Handshake {
    Handshake {
        version: ProtocolVersion::new(1, 0),
        schema_hash: 7,
    }
}

/// SplitMix64: the same seed, the same run, everywhere.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn chance(&mut self, permille: u64) -> bool {
        self.below(1000) < permille
    }

    fn between(&mut self, low: u64, high: u64) -> u64 {
        low + self.below(high - low + 1)
    }
}

type Inboxes = Rc<RefCell<BTreeMap<u64, VecDeque<(u64, Vec<u8>)>>>>;

/// One socket on the model network, with the address table of `UdpTransport`.
struct Node {
    net: Inboxes,
    me: u64,
    by_addr: BTreeMap<u64, PeerId>,
    by_peer: BTreeMap<PeerId, u64>,
    next_id: u64,
    /// A closed socket takes nothing any more.
    closes: bool,
}

impl Node {
    fn open(net: &Inboxes, addr: u64, closes: bool) -> Self {
        net.borrow_mut().insert(addr, VecDeque::new());
        Self {
            net: Rc::clone(net),
            me: addr,
            by_addr: BTreeMap::new(),
            by_peer: BTreeMap::new(),
            next_id: 1,
            closes,
        }
    }

    fn peer_for(&mut self, addr: u64) -> Option<PeerId> {
        if let Some(p) = self.by_addr.get(&addr) {
            return Some(*p);
        }
        if self.by_addr.len() >= MAX_ADDRESSES {
            return None;
        }
        let id = PeerId(self.next_id);
        self.next_id += 1;
        self.by_addr.insert(addr, id);
        self.by_peer.insert(id, addr);
        Some(id)
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        if self.closes {
            self.net.borrow_mut().remove(&self.me);
        }
    }
}

impl Transport for Node {
    fn send(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), TransportError> {
        let addr = *self
            .by_peer
            .get(&to)
            .ok_or(TransportError::UnknownPeer(to))?;
        if let Some(inbox) = self.net.borrow_mut().get_mut(&addr)
            && inbox.len() < INBOX
        {
            inbox.push_back((self.me, bytes.to_vec()));
        }
        Ok(())
    }

    fn recv(&mut self) -> Option<(PeerId, Vec<u8>)> {
        loop {
            let (from, bytes) = self.net.borrow_mut().get_mut(&self.me)?.pop_front()?;
            if let Some(peer) = self.peer_for(from) {
                return Some((peer, bytes));
            }
        }
    }

    fn forget(&mut self, peer: PeerId) {
        if let Some(addr) = self.by_peer.remove(&peer) {
            self.by_addr.remove(&addr);
        }
    }

    fn tracked_peers(&self) -> usize {
        self.by_addr.len()
    }
}

/// What a guest does with its time in the game.
#[derive(Clone, Copy, Debug)]
enum Plan {
    /// Plays and says goodbye.
    Leave { at: u64 },
    /// Plays, then the machine is off: no goodbye, and no return.
    Vanish { at: u64 },
    /// Plays, goes quiet (a line that broke) and comes back with the same game, token and name.
    Break { at: u64, back: u64 },
    /// Plays, goes off without a goodbye and starts the game again under the same name (a new token, a new port).
    Restart { at: u64, back: u64 },
    /// Is not let in (a wrong password, another build) and gives up.
    Refused { at: u64 },
    /// The host throws it out.
    Kicked { at: u64 },
}

struct Guest {
    client: Option<ClientEndpoint<Node>>,
    name: String,
    plan: Plan,
    tick: u32,
    /// Has the host told it its seat.
    seated: bool,
    /// The slot it was told.
    slot: u8,
    /// `Break`: until when its machine is quiet.
    quiet_until: Option<u64>,
}

#[derive(Default, Debug)]
struct Counts {
    joined: u64,
    rejoined: u64,
    left: u64,
    refused_guests: u64,
    kicked: u64,
    restarts: u64,
    strangers: u64,
    peak: BTreeMap<&'static str, usize>,
}

struct Sim {
    now: u64,
    rng: Rng,
    net: Inboxes,
    host: HostEndpoint<Node>,
    guests: Vec<Guest>,
    next_addr: u64,
    tick: u32,
    counts: Counts,
    /// Stranger addresses are used once.
    next_stranger: u64,
    /// Games started again after a crash: (name, when).
    restarts: Vec<(String, u64)>,
}

const HOST_ADDR: u64 = 1;
/// A small pool, so that names meet: a guest comes back, or comes while another has the name.
const NAMES: [&str; 7] = ["Ann", "Bob", "Cy", "Dee", "Eve", "Fay", "Gus"];

impl Sim {
    fn new(seed: u64) -> Self {
        let net: Inboxes = Rc::default();
        let mut cfg = HostConfig::new(hs());
        cfg.password = Some(PASSWORD.to_vec());
        let host = HostEndpoint::new(Node::open(&net, HOST_ADDR, false), cfg);
        Self {
            now: 0,
            rng: Rng(seed),
            net,
            host,
            guests: Vec::new(),
            next_addr: 1000,
            tick: 0,
            counts: Counts::default(),
            next_stranger: 1 << 40,
            restarts: Vec::new(),
        }
    }

    fn connect(&mut self, name: &str, plan: Plan, wrong_password: bool, other_build: bool) {
        let addr = self.next_addr;
        self.next_addr += 1;
        let mut node = Node::open(&self.net, addr, true);
        let server = node.peer_for(HOST_ADDR).unwrap();
        let mut handshake = hs();
        if other_build {
            handshake.version = ProtocolVersion::new(1, 1);
        }
        let mut cfg = ClientConfig::new(handshake, name);
        cfg.password = if wrong_password {
            b"letmein".to_vec()
        } else {
            PASSWORD.to_vec()
        };
        let client = ClientEndpoint::connect(node, server, cfg, self.now);
        self.guests.push(Guest {
            client: Some(client),
            name: name.to_owned(),
            plan,
            tick: 0,
            seated: false,
            slot: 0,
            quiet_until: None,
        });
    }

    /// Somebody new arrives, by the odds below.
    fn arrive(&mut self) {
        let name = NAMES[self.rng.below(NAMES.len() as u64) as usize];
        let stay = self.rng.between(2, 40) * SECOND;
        let at = self.now + stay;
        let plan = match self.rng.below(100) {
            0..=29 => Plan::Leave { at },
            30..=44 => Plan::Vanish { at },
            45..=59 => Plan::Break {
                at,
                back: at + self.rng.between(3, 90) * SECOND,
            },
            60..=71 => Plan::Restart {
                at,
                back: at + self.rng.between(1, 30) * SECOND,
            },
            72..=87 => Plan::Refused {
                at: self.now + 4 * SECOND,
            },
            _ => Plan::Kicked { at },
        };
        let refused = matches!(plan, Plan::Refused { .. });
        let wrong = refused && self.rng.chance(600);
        self.connect(name, plan, wrong, refused && !wrong);
        if refused {
            self.counts.refused_guests += 1;
        }
    }

    /// A datagram from somewhere that never came before and never comes again: nonsense, or the things a client says.
    fn stranger(&mut self) {
        let addr = self.next_stranger;
        self.next_stranger += 1;
        let len = self.rng.between(1, 200) as usize;
        let mut bytes: Vec<u8> = (0..len).map(|_| self.rng.next() as u8).collect();
        match self.rng.below(4) {
            // A first byte that the session and the wire both know, then nonsense.
            0 => bytes[0] = (self.rng.below(8)) as u8,
            1 => bytes[0] = 0x80 | (self.rng.below(16)) as u8,
            2 => bytes[0] = 0xFF,
            _ => {}
        }
        if let Some(inbox) = self.net.borrow_mut().get_mut(&HOST_ADDR)
            && inbox.len() < INBOX
        {
            inbox.push_back((addr, bytes));
        }
        self.counts.strangers += 1;
    }

    fn host_step(&mut self) {
        let now = self.now;
        self.host.set_tick(self.tick);
        for event in self.host.poll(now) {
            match event {
                HostEvent::Joined { .. } => self.counts.joined += 1,
                HostEvent::Rejoined { .. } => self.counts.rejoined += 1,
                HostEvent::Left { .. } => self.counts.left += 1,
                _ => {}
            }
        }
        if self.rng.chance(60) {
            self.host.send_event(b"a door opens");
        }
        // A snapshot for whoever takes one, now and then.
        if self.tick.is_multiple_of(6) {
            let bytes: Vec<u8> = (0..1500u32).map(|i| (i ^ self.tick) as u8).collect();
            for slot in 1..4 {
                if self.host.takes_snapshot(slot) {
                    let acked = self.host.input_ack(slot).unwrap_or(0);
                    self.host.send_snapshot(slot, self.tick, acked, &bytes);
                }
            }
        }
        self.host.flush(now);
    }

    fn guests_step(&mut self) {
        let now = self.now;
        let mut again: Vec<(String, u64)> = Vec::new();
        let mut kicks: Vec<u8> = Vec::new();
        for g in &mut self.guests {
            // The plan's moment.
            let fire = match g.plan {
                Plan::Leave { at }
                | Plan::Vanish { at }
                | Plan::Break { at, .. }
                | Plan::Restart { at, .. }
                | Plan::Refused { at }
                | Plan::Kicked { at } => now >= at,
            };
            if fire {
                match g.plan {
                    Plan::Leave { .. } | Plan::Refused { .. } => {
                        if let Some(c) = g.client.as_mut() {
                            c.disconnect();
                            c.flush(now);
                        }
                        g.client = None;
                    }
                    Plan::Vanish { .. } => g.client = None,
                    Plan::Restart { back, .. } => {
                        g.client = None;
                        again.push((g.name.clone(), back));
                    }
                    Plan::Break { back, .. } => {
                        g.quiet_until = Some(back);
                        // After the return it stays a while and leaves.
                        g.plan = Plan::Leave {
                            at: back + 10 * SECOND,
                        };
                    }
                    Plan::Kicked { .. } => {
                        if g.seated {
                            kicks.push(g.slot);
                        }
                        g.plan = Plan::Leave {
                            at: now + 5 * SECOND,
                        };
                    }
                }
            }
            if g.quiet_until.is_some_and(|until| now < until) {
                continue;
            }
            g.quiet_until = None;
            let Some(c) = g.client.as_mut() else { continue };
            for event in c.poll(now) {
                if let ClientEvent::Connected { slot } = event {
                    g.seated = true;
                    g.slot = slot;
                }
            }
            if c.is_connected() {
                g.tick += 3;
                c.send_input(g.tick, &[1; 22]);
            }
            c.flush(now);
        }
        for slot in kicks {
            self.host.kick(slot, "the host says so");
            self.counts.kicked += 1;
        }
        self.restarts.extend(again);
        self.guests.retain(|g| g.client.is_some());
    }

    /// One step of 50 ms: everybody acts, then time passes. `busy`: whether newcomers and strangers come.
    fn step(&mut self, busy: bool) {
        self.now += STEP_US;
        self.tick += 3;
        if busy {
            // About one newcomer in 8 s (a few are in at a time, the table is full now and then), a stranger every ~0.5 s.
            if self.rng.below(10_000) < 60 {
                self.arrive();
            }
            if self.rng.chance(100) {
                self.stranger();
            }
        }
        let now = self.now;
        let due: Vec<(String, u64)> = self
            .restarts
            .iter()
            .filter(|(_, back)| *back <= now)
            .cloned()
            .collect();
        self.restarts.retain(|(_, back)| *back > now);
        for (name, _) in due {
            let at = now + self.rng.between(5, 40) * SECOND;
            self.connect(&name, Plan::Leave { at }, false, false);
            self.counts.restarts += 1;
        }
        self.host_step();
        self.guests_step();
    }

    /// Notes the most of each table so far, and fails when one is above its bound.
    fn measure(&mut self) {
        for (name, n) in self.host.sizes() {
            let peak = self.counts.peak.entry(name).or_insert(0);
            *peak = (*peak).max(n);
            if let Some(bound) = bound_of(name) {
                assert!(
                    n <= bound,
                    "{name}: {n} is above {bound} at {} s: {:?}",
                    self.now / SECOND,
                    self.host.sizes()
                );
            }
        }
    }
}

/// What a table may hold at any time, whatever number of guests came: the host's seats, or a number that the code names.
fn bound_of(name: &str) -> Option<usize> {
    Some(match name {
        // Three guests (the host's own seat is the fourth).
        "clients" | "held clients" | "session peers" | "seats seated" | "seats held"
        | "session reserved" | "session preferred" => 3,
        // `MAX_UNKNOWN_TRACKED`.
        "strangers" => 64,
        // Thrown out within the last minute (a few a minute here).
        "kicked" => 32,
        // `MAX_REFUSED_TRACKED`.
        "refused" => 256,
        // The log keeps its last events.
        "event log" => 2048,
        "pending events" | "session events" => 256,
        // `MAX_TRACKED_PEERS`.
        "session failures" => 1024,
        "session banned" => 0,
        // Three guests, the ones kept for a seat, the strangers, the thrown out and the refused.
        "transport peers" => 3 + 3 + 64 + 32 + 256 + 8,
        // Up to 64 snapshots of 1500 bytes for each of three.
        "snapshots kept" => 3 * 64,
        _ => return None,
    })
}

/// Runs `minutes` of virtual time with newcomers, then lets everybody go and waits for the host to forget them.
fn run(seed: u64, minutes: u64) -> Sim {
    let mut sim = Sim::new(seed);
    let steps = minutes * 60 * SECOND / STEP_US;
    for i in 0..steps {
        sim.step(true);
        if i % 40 == 0 {
            sim.measure();
        }
    }
    // Everybody's machine goes off without a goodbye, and nobody new comes.
    sim.guests.clear();
    sim.restarts.clear();
    for i in 0..(5 * 60 * SECOND / STEP_US) {
        sim.step(false);
        if i % 40 == 0 {
            sim.measure();
        }
    }
    sim
}

fn assert_empty(sim: &Sim) {
    let sizes = sim.host.sizes();
    for (name, n) in &sizes {
        match *name {
            // The log keeps its last events; refused addresses are kept up to a number, with what the transport keeps for them.
            "event log" => assert!(*n <= 2048, "{sizes:?}"),
            "refused" => assert!(*n <= 256, "{sizes:?}"),
            "transport peers" => assert!(*n <= 256, "{sizes:?}"),
            // The lockout of those who tried a wrong password is kept as long as the peer is (a number of them).
            "session failures" => assert!(*n <= 1024, "{sizes:?}"),
            _ => assert_eq!(*n, 0, "{name} is not empty after everybody went: {sizes:?}"),
        }
    }
    assert_eq!(sim.host.client_count(), 0);
}

fn say(sim: &Sim, what: &str) {
    println!("{what}: {:?}\n   peaks {:?}", sim.counts, sim.counts.peak);
}

#[test]
fn some_hundreds_of_guests_come_and_go_and_the_host_keeps_nothing() {
    let sim = run(1, 20);
    say(&sim, "20 minutes");
    let c = &sim.counts;
    assert!(c.joined > 50, "{c:?}");
    assert!(c.rejoined > 2, "guests came back to their seats: {c:?}");
    assert!(c.restarts > 2, "{c:?}");
    assert!(c.kicked > 1, "{c:?}");
    assert!(c.refused_guests > 10, "{c:?}");
    assert_empty(&sim);
}

/// Thousands of joins: the bounds are the same as for the hundreds. Slow in a debug build (minutes), so it is run by the nightly
/// job in a release build: `cargo test -p ss2-transport --release --test churn -- --ignored`. `SS2_CHURN_HOURS` (12) is the virtual
/// time of one run and `SS2_CHURN_SEEDS` (1) how many runs, each with its own seed.
#[test]
#[ignore = "hours of virtual time: run in release by the nightly job"]
fn thousands_of_joins_over_hours_need_no_more_than_hundreds() {
    let number = |key: &str, or: u64| {
        std::env::var(key)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(or)
    };
    let (hours, seeds) = (number("SS2_CHURN_HOURS", 12), number("SS2_CHURN_SEEDS", 1));
    for seed in 0..seeds {
        let sim = run(100 + seed, hours * 60);
        say(&sim, &format!("{hours} hours, seed {}", 100 + seed));
        let c = &sim.counts;
        assert!(c.joined > 150 * hours, "{c:?}");
        assert_empty(&sim);
    }
}
