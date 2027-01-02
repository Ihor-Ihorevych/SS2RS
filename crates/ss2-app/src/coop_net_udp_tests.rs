//! Co-op over real UDP sockets on `127.0.0.1` (T08-046): the same fake games as `coop_net_tests`, through the
//! sockets `CoopApp` opens, and through the same sockets behind a lossy `Impaired` link.
//!
//! The frames run on an injected clock (16.7 ms a frame, bigger jumps for the slow cases); each frame also sleeps a
//! millisecond so the datagrams cross the real socket. Ports are ephemeral.

use std::cell::RefCell;
use std::time::Duration;

use super::*;
use crate::coop_runtime::{ConnState, CoopRole, extract_args};
use ss2_game::coop::PlayerSlot;
use ss2_net::netsim::LinkConfig;
use ss2_transport::Impaired;

const DT: f32 = 1.0 / 60.0;
const FRAME_US: u64 = 16_667;
const LEVEL: &str = "1_1_jungle";
/// Bytes of the fake world: several datagrams of 1200.
const BLOB: usize = 6000;

#[derive(Default)]
struct FakeHost {
    seated: Vec<u8>,
    added: u32,
    left: Vec<u8>,
    steps: u32,
    /// (slot, yaw) of every remote input the game was stepped with.
    inputs: Vec<(u8, f32)>,
    events: Vec<Vec<u8>>,
    sent: RefCell<Vec<(u8, Vec<u8>)>>,
    /// T08-013b: the seats whose client said it was ready, and the ticks a loading joiner's body was protected.
    resynced: Vec<u8>,
    protected: u32,
    /// Snapshots made for a seat before its client was ready (there must be none).
    unsynced: std::cell::Cell<u32>,
    /// The size of the fake world; 0 is [`BLOB`].
    blob: usize,
}

impl CoopHost for FakeHost {
    fn add_player(&mut self, slot: PlayerSlot, _name: &str) -> bool {
        self.seated.push(slot.0);
        self.added += 1;
        true
    }
    fn remove_player(&mut self, slot: PlayerSlot) {
        self.seated.retain(|s| *s != slot.0);
        self.left.push(slot.0);
    }
    fn step(&mut self, inputs: &[(PlayerSlot, NetInput)], _dt: f32) {
        self.steps += 1;
        for (s, i) in inputs {
            if s.0 > 0 {
                self.inputs.push((s.0, i.yaw));
            }
        }
        if !self.seated.is_empty() && self.steps.is_multiple_of(20) {
            self.events.push(vec![(self.steps / 20 % 256) as u8]);
        }
    }
    fn snapshot(&self, viewer: PlayerSlot) -> Vec<u8> {
        // Mostly steady bytes with a changing head, like a real world.
        if !self.resynced.contains(&viewer.0) {
            self.unsynced.set(self.unsynced.get() + 1);
        }
        let len = if self.blob == 0 { BLOB } else { self.blob };
        let mut b: Vec<u8> = (0..len)
            .map(|i| (i as u32).wrapping_mul(2_654_435_761).to_le_bytes()[2])
            .collect();
        b[0] = viewer.0;
        b[1..5].copy_from_slice(&self.steps.to_le_bytes());
        self.sent.borrow_mut().push((viewer.0, b.clone()));
        b
    }
    fn take_events(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.events)
    }
    fn resync_client(&mut self, slot: u8) {
        self.resynced.push(slot);
    }
    fn protect_joiner(&mut self, _slot: u8) {
        self.protected += 1;
    }
}

#[derive(Default)]
struct FakeReplica {
    local: Option<u8>,
    became: u32,
    predicted: u32,
    snapshots: Vec<(u32, u32, Vec<u8>)>,
    events: Vec<Vec<u8>>,
}

impl CoopReplica for FakeReplica {
    fn become_replica(&mut self, local: PlayerSlot) {
        self.local = Some(local.0);
        self.became += 1;
    }
    fn predict(&mut self, _tick: u32, _input: &NetInput, _dt: f32) {
        self.predicted += 1;
    }
    fn apply_snapshot(&mut self, tick: u32, acked: u32, bytes: &[u8]) {
        self.snapshots.push((tick, acked, bytes.to_vec()));
    }
    fn apply_event(&mut self, bytes: &[u8]) {
        self.events.push(bytes.to_vec());
    }
}

struct Client<T: Transport> {
    rt: ClientRuntime<NetClientLink<T>>,
    g: FakeReplica,
    yaw: f32,
    paused: bool,
    /// The app is loading the level: it only keeps the connection alive (`idle`), as `CoopApp` does.
    loading: bool,
}

struct Rig<T: Transport> {
    host: HostRuntime<NetHostLink<T>>,
    hg: FakeHost,
    clients: Vec<Client<T>>,
    now: u64,
    port: u16,
    /// The host does not run any more (it vanished without a goodbye).
    host_gone: bool,
}

impl<T: Transport> Rig<T> {
    fn new(host: HostRuntime<NetHostLink<T>>, port: u16) -> Self {
        Self {
            host,
            hg: FakeHost::default(),
            clients: Vec::new(),
            now: 0,
            port,
            host_gone: false,
        }
    }

    fn push_client(&mut self, rt: ClientRuntime<NetClientLink<T>>) -> usize {
        self.clients.push(Client {
            rt,
            g: FakeReplica::default(),
            yaw: 0.0,
            paused: false,
            loading: false,
        });
        self.clients.len() - 1
    }

    /// One frame of everybody; `dt` is the game time that passes.
    fn step(&mut self, dt: f32, advance_us: u64) {
        self.now += advance_us;
        std::thread::sleep(Duration::from_millis(1));
        if !self.host_gone {
            self.host
                .frame(&mut self.hg, &NetInput::default(), dt, self.now);
        }
        for c in &mut self.clients {
            if c.loading && !c.paused {
                c.rt.idle(self.now);
            } else if !c.paused {
                c.yaw += 0.001;
                let input = NetInput {
                    yaw: c.yaw,
                    ..NetInput::default()
                };
                c.rt.frame(&mut c.g, &input, dt, self.now);
            }
        }
    }

    fn run(&mut self, frames: usize) {
        for _ in 0..frames {
            self.step(DT, FRAME_US);
        }
    }

    /// Runs until `done` or `max` frames; whether it was reached.
    fn run_until(&mut self, max: usize, done: impl Fn(&Self) -> bool) -> bool {
        for _ in 0..max {
            if done(self) {
                return true;
            }
            self.step(DT, FRAME_US);
        }
        done(self)
    }

    /// Lets `us` microseconds of the clock pass in big steps, without game time.
    fn jump(&mut self, us: u64) {
        let end = self.now + us;
        while self.now < end {
            self.step(0.0, 250_000);
        }
    }

    fn connected(&self, i: usize) -> Option<u8> {
        match self.clients[i].rt.state() {
            ConnState::Connected(s) => Some(s.0),
            _ => None,
        }
    }
}

fn udp_rig() -> Rig<UdpTransport> {
    let host = udp_host(0).unwrap();
    let port = host
        .link()
        .endpoint()
        .transport()
        .local_addr()
        .unwrap()
        .port();
    Rig::new(host, port)
}

fn join_udp(rig: &mut Rig<UdpTransport>, addr: &str, name: &str) -> usize {
    let rt = udp_client(addr, name, rig.now).unwrap();
    rig.push_client(rt)
}

fn lossy() -> LinkConfig {
    // Each node applies it to what it sends and to what it receives: about 100 ms one way, about 5 % lost.
    LinkConfig {
        latency_us: 25_000,
        jitter_us: 5_000,
        loss_ppm: 12_500,
        ..LinkConfig::default()
    }
}

fn impaired_rig(seed: u64) -> Rig<Impaired<UdpTransport>> {
    let t = UdpTransport::bind("127.0.0.1:0").unwrap();
    let port = t.local_addr().unwrap().port();
    let host = host_over(Impaired::new(t, lossy(), seed));
    Rig::new(host, port)
}

fn join_impaired(rig: &mut Rig<Impaired<UdpTransport>>, name: &str, seed: u64) -> usize {
    let remote: SocketAddr = format!("127.0.0.1:{}", rig.port).parse().unwrap();
    let mut t = client_socket(remote).unwrap();
    let server = t.connect_to(remote);
    let rt = client_over(Impaired::new(t, lossy(), seed), server, name, rig.now);
    rig.push_client(rt)
}

/// What a client must have seen: inputs in order, snapshots of the host's, events once and in order.
fn check_streams<T: Transport>(rig: &Rig<T>, i: usize, slot: u8) {
    let yaws: Vec<f32> = rig
        .hg
        .inputs
        .iter()
        .filter(|(s, _)| *s == slot)
        .map(|(_, y)| *y)
        .collect();
    assert!(yaws.len() > 100, "inputs reach step: {}", yaws.len());
    assert!(
        yaws.windows(2).all(|w| w[0] <= w[1]),
        "the inputs arrive in order"
    );
    let distinct = yaws.windows(2).filter(|w| w[0] < w[1]).count();
    assert!(distinct > 30, "most inputs are used: {distinct}");

    let c = &rig.clients[i];
    assert!(c.g.snapshots.len() > 20, "{}", c.g.snapshots.len());
    // Every received snapshot is one the host sent, in the order it sent them (deltas and fragments rebuilt exactly).
    let sent = rig.hg.sent.borrow();
    let sent: Vec<&Vec<u8>> = sent
        .iter()
        .filter(|(v, _)| *v == slot)
        .map(|(_, b)| b)
        .collect();
    let mut at = 0;
    for (tick, _, bytes) in &c.g.snapshots {
        assert_eq!(
            bytes.len(),
            rig.hg.blob.max(BLOB * usize::from(rig.hg.blob == 0))
        );
        let found = sent[at..].iter().position(|s| *s == bytes);
        let Some(k) = found else {
            panic!("the snapshot of tick {tick} is not what the host sent (or out of order)");
        };
        at += k;
    }
    assert!(
        c.g.snapshots.windows(2).all(|w| w[0].0 < w[1].0),
        "snapshots reach the game in tick order"
    );

    assert!(!c.g.events.is_empty(), "events arrive");
    let nums: Vec<u8> = c.g.events.iter().map(|e| e[0]).collect();
    assert!(
        nums.windows(2).all(|w| w[1] == w[0].wrapping_add(1)),
        "events once, in order, none missing: {nums:?}"
    );
}

#[test]
fn a_client_joins_over_real_sockets_and_both_directions_flow() {
    let mut rig = udp_rig();
    let addr = format!("127.0.0.1:{}", rig.port);
    let i = join_udp(&mut rig, &addr, "Ann");
    assert!(rig.run_until(400, |r| r.connected(i) == Some(1)), "joins");
    rig.run(300);
    assert_eq!(rig.hg.seated, [1]);
    assert_eq!(rig.clients[i].g.local, Some(1));
    check_streams(&rig, i, 1);
    let acked = rig.clients[i].g.snapshots.last().unwrap().1;
    assert!(acked > 0 && acked <= rig.clients[i].rt.input_tick());
}

#[test]
fn localhost_by_name_reaches_a_host_on_ipv4() {
    let mut rig = udp_rig();
    let addr = format!("localhost:{}", rig.port);
    let i = join_udp(&mut rig, &addr, "Ann");
    assert!(
        rig.run_until(400, |r| r.connected(i) == Some(1)),
        "`localhost` may resolve to ::1 first, but the host listens on IPv4"
    );
}

#[test]
fn the_address_forms_of_the_command_line() {
    let parse = |a: &[&str]| {
        extract_args(a.iter().map(|s| (*s).to_owned()).collect())
            .unwrap()
            .0
            .unwrap()
            .role
    };
    for (given, want) in [
        ("localhost", "localhost:25600"),
        ("127.0.0.1", "127.0.0.1:25600"),
        ("127.0.0.1:777", "127.0.0.1:777"),
        ("[::1]", "[::1]:25600"),
        ("[::1]:9", "[::1]:9"),
    ] {
        assert_eq!(
            parse(&["--connect", given]),
            CoopRole::Client { addr: want.into() },
            "{given}"
        );
    }
    assert_eq!(
        parse(&["--host"]),
        CoopRole::Host { port: 25600 },
        "no port: the default"
    );
    // A bad address is an error with the flag in it, not a panic.
    for bad in ["", "no such host.invalid", "127.0.0.1"] {
        let e = udp_client(bad, "x", 0).err().expect(bad);
        assert!(e.contains("--connect"), "{e}");
    }
}

#[test]
fn a_second_client_gets_the_second_seat() {
    let mut rig = udp_rig();
    let addr = format!("127.0.0.1:{}", rig.port);
    let a = join_udp(&mut rig, &addr, "Ann");
    assert!(rig.run_until(400, |r| r.connected(a) == Some(1)));
    let b = join_udp(&mut rig, &addr, "Bob");
    assert!(rig.run_until(400, |r| r.connected(b) == Some(2)));
    rig.run(200);
    assert_eq!(rig.hg.seated, [1, 2]);
    assert_eq!(rig.clients[b].g.local, Some(2));
    check_streams(&rig, b, 2);
    // The first one is still served.
    let before = rig.clients[a].g.snapshots.len();
    rig.run(60);
    assert!(rig.clients[a].g.snapshots.len() > before);
}

#[test]
fn a_client_that_went_quiet_gets_its_seat_back_within_the_hold() {
    let mut rig = udp_rig();
    let addr = format!("127.0.0.1:{}", rig.port);
    let a = join_udp(&mut rig, &addr, "Ann");
    assert!(rig.run_until(400, |r| r.connected(a) == Some(1)));
    rig.run(60);
    // The client stops for 15 s (the host's idle timeout is 10 s, the seat hold 60 s).
    rig.clients[a].paused = true;
    rig.jump(15_000_000);
    assert_eq!(rig.hg.seated, [1], "the seat is held, not freed");
    assert!(rig.hg.left.is_empty());
    rig.clients[a].paused = false;
    let before = rig.clients[a].g.snapshots.len();
    assert!(
        // The host forgot the quiet client's address and tells it so at its first datagram; it rejoins at once
        // (about 1 s of frames), not after its own 10 s idle timeout.
        rig.run_until(90, |r| r.clients[a].g.snapshots.len() > before + 10),
        "the client is served again: {:?}",
        rig.clients[a].rt.state()
    );
    rig.run(120);
    assert_eq!(rig.hg.seated, [1]);
    assert_eq!(rig.hg.added, 1, "the same seat, not a new player");
    assert!(rig.hg.left.is_empty());
    let late = rig.hg.inputs.len();
    rig.run(60);
    assert!(
        rig.hg.inputs.len() > late,
        "its inputs reach the game again"
    );
}

#[test]
fn a_silent_client_times_out_and_frees_its_seat() {
    let mut rig = udp_rig();
    let addr = format!("127.0.0.1:{}", rig.port);
    let a = join_udp(&mut rig, &addr, "Ann");
    assert!(rig.run_until(400, |r| r.connected(a) == Some(1)));
    rig.clients[a].paused = true;
    // 10 s idle, then the 60 s hold.
    rig.jump(75_000_000);
    assert_eq!(rig.hg.left, [1]);
    assert!(rig.hg.seated.is_empty());
    // A newcomer takes a seat again.
    let b = join_udp(&mut rig, &addr, "Bob");
    assert!(rig.run_until(400, |r| r.connected(b).is_some()));
}

#[test]
fn a_client_that_leaves_on_purpose_frees_its_seat_at_once() {
    let mut rig = udp_rig();
    let addr = format!("127.0.0.1:{}", rig.port);
    let a = join_udp(&mut rig, &addr, "Ann");
    assert!(rig.run_until(400, |r| r.connected(a) == Some(1)));
    rig.clients[a].rt.disconnect();
    assert!(
        rig.run_until(200, |r| r.hg.seated.is_empty()),
        "{:?}",
        rig.hg.seated
    );
}

#[test]
fn over_a_lossy_link_a_client_joins_and_streams_flow() {
    let mut rig = impaired_rig(7);
    let i = join_impaired(&mut rig, "Ann", 11);
    assert!(
        rig.run_until(1500, |r| r.connected(i) == Some(1)),
        "joins over 100 ms and 5 % loss"
    );
    rig.run(900);
    assert_eq!(rig.hg.seated, [1]);
    // Inputs and snapshots are lossy by design; events are reliable and keep their order.
    let c = &rig.clients[i];
    assert!(c.g.snapshots.len() > 100, "{}", c.g.snapshots.len());
    let nums: Vec<u8> = c.g.events.iter().map(|e| e[0]).collect();
    assert!(nums.len() > 20, "{nums:?}");
    assert!(
        nums.windows(2).all(|w| w[1] == w[0].wrapping_add(1)),
        "events once, in order, none missing: {nums:?}"
    );
    let yaws: Vec<f32> = rig.hg.inputs.iter().map(|(_, y)| *y).collect();
    assert!(yaws.windows(2).all(|w| w[0] <= w[1]));
    assert!(yaws.len() > 300);
    // What arrived is what the host sent.
    let sent = rig.hg.sent.borrow();
    let mut at = 0;
    for (tick, _, bytes) in &c.g.snapshots {
        let k = sent[at..]
            .iter()
            .position(|(v, s)| *v == 1 && s == bytes)
            .unwrap_or_else(|| panic!("snapshot {tick} is not what the host sent"));
        at += k;
    }
}

#[test]
fn over_a_lossy_link_two_clients_are_seated() {
    let mut rig = impaired_rig(3);
    let a = join_impaired(&mut rig, "Ann", 9);
    let b = join_impaired(&mut rig, "Cy", 13);
    assert!(rig.run_until(2500, |r| r.connected(a).is_some()
        && r.connected(b).is_some()));
    let mut seats = [rig.connected(a).unwrap(), rig.connected(b).unwrap()];
    seats.sort_unstable();
    assert_eq!(seats, [1, 2]);
}

// ---------------------------------------------------------------------------------------------------------------
// T08-074: what goes wrong when joining or playing, and what the connection says then.
// ---------------------------------------------------------------------------------------------------------------

/// A UDP transport whose link can be cut: while `down`, nothing is sent and what arrives is thrown away.
struct Blackout {
    inner: UdpTransport,
    down: std::rc::Rc<std::cell::Cell<bool>>,
}

impl Transport for Blackout {
    fn send(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), ss2_transport::TransportError> {
        if self.down.get() {
            return Ok(());
        }
        self.inner.send(to, bytes)
    }
    fn recv(&mut self) -> Option<(PeerId, Vec<u8>)> {
        let got = self.inner.recv();
        if self.down.get() { None } else { got }
    }
    fn forget(&mut self, peer: PeerId) {
        self.inner.forget(peer);
    }
    fn advance(&mut self, now_us: u64) {
        self.inner.advance(now_us);
    }
}

fn refusal_of(rig: &Rig<UdpTransport>, i: usize) -> Option<String> {
    match rig.clients[i].rt.state() {
        ConnState::Refused(r) => Some(r.clone()),
        _ => None,
    }
}

#[test]
fn nobody_listening_ends_in_no_answer_after_the_connect_timeout() {
    // A port that was free a moment ago and has nobody on it.
    let port = {
        let t = UdpTransport::bind("127.0.0.1:0").unwrap();
        t.local_addr().unwrap().port()
    };
    let addr = format!("127.0.0.1:{port}");
    let mut rt = udp_client(&addr, "Ann", 0).unwrap();
    rt.idle(1_000_000);
    assert_eq!(*rt.state(), ConnState::Connecting);
    let mut now = 1_000_000;
    while now < 12_000_000 && *rt.state() == ConnState::Connecting {
        now += 250_000;
        rt.idle(now);
    }
    let ConnState::Refused(why) = rt.state() else {
        panic!("{:?}", rt.state())
    };
    assert!(
        now <= 11_000_000,
        "it gives up after the 10 s timeout: {now}"
    );
    let text = ss2_ui::coop_addr::refused_text(why, &addr);
    assert_eq!(
        text,
        format!("No answer from {addr}. Is the host running and the port open?")
    );
}

#[test]
fn a_second_client_with_the_same_name_is_refused_in_words() {
    let mut rig = udp_rig();
    let addr = format!("127.0.0.1:{}", rig.port);
    let a = join_udp(&mut rig, &addr, "Ann");
    assert!(rig.run_until(400, |r| r.connected(a) == Some(1)));
    let b = join_udp(&mut rig, &addr, "Ann");
    assert!(rig.run_until(400, |r| refusal_of(r, b).is_some()));
    let text = ss2_ui::coop_addr::refused_text(&refusal_of(&rig, b).unwrap(), &addr);
    assert!(text.starts_with("That name is taken"), "{text}");
    assert_eq!(rig.hg.seated, [1], "the refused one has no seat");
    assert_eq!(rig.connected(a), Some(1));
}

/// T08-090: only who knows the password gets a seat; the refusal is the word the menu asks again on.
#[test]
fn a_game_with_a_password_seats_only_who_knows_it() {
    let t = UdpTransport::bind("127.0.0.1:0").unwrap();
    let port = t.local_addr().unwrap().port();
    let mut rig = Rig::new(super::host_with(t, "pw"), port);
    let addr = format!("127.0.0.1:{port}");
    let a = join_udp(&mut rig, &addr, "Ann");
    assert!(rig.run_until(400, |r| refusal_of(r, a).is_some()));
    let why = refusal_of(&rig, a).unwrap();
    assert!(why.contains("wrong password"), "{why}");
    let text = ss2_ui::coop_addr::refused_text(&why, &addr);
    assert!(text.contains("wrong password"), "{text}");
    assert!(rig.hg.seated.is_empty());

    let remote = addr.parse().unwrap();
    let mut t = client_socket(remote).unwrap();
    let server = t.connect_to(remote);
    let mut rt = super::client_with(t, server, "Bob", "pw", 0);
    let mut now = rig.now;
    for _ in 0..400 {
        rig.run_until(1, |_| false);
        now += 16_667;
        rt.idle(now);
        if matches!(rt.state(), ConnState::Connected(_)) {
            return;
        }
    }
    panic!("{:?}", rt.state());
}

#[test]
fn a_full_host_says_so() {
    let t = UdpTransport::bind("127.0.0.1:0").unwrap();
    let port = t.local_addr().unwrap().port();
    let mut cfg = HostConfig::new(handshake());
    cfg.max_players = 2; // the host's own seat and one client
    cfg.tick_hz = TICK_HZ;
    cfg.mod_hash = MOD_HASH;
    let host = HostRuntime::new(NetHostLink::new(HostEndpoint::new(t, cfg)));
    let mut rig = Rig::new(host, port);
    let addr = format!("127.0.0.1:{port}");
    let a = join_udp(&mut rig, &addr, "Ann");
    assert!(rig.run_until(400, |r| r.connected(a).is_some()));
    let b = join_udp(&mut rig, &addr, "Bob");
    assert!(rig.run_until(400, |r| refusal_of(r, b).is_some()));
    let text = ss2_ui::coop_addr::refused_text(&refusal_of(&rig, b).unwrap(), &addr);
    assert!(text.starts_with("The host is full"), "{text}");
}

/// T08-131: the seat of the machine a server runs on is nobody's, so a server for two lets two in.
#[test]
fn as_many_can_play_on_a_dedicated_server_as_it_says() {
    assert_eq!(
        super::seats_for(4, false),
        4,
        "a host at home is one of them"
    );
    assert_eq!(
        super::seats_for(8, true),
        8,
        "there are no more than eight seats"
    );
    let t = UdpTransport::bind("127.0.0.1:0").unwrap();
    let port = t.local_addr().unwrap().port();
    let mut rig = Rig::new(super::host_for(t, "", super::seats_for(2, true)), port);
    let addr = format!("127.0.0.1:{port}");
    for (name, slot) in [("Ann", 1), ("Bob", 2)] {
        let c = join_udp(&mut rig, &addr, name);
        assert!(
            rig.run_until(400, |r| r.connected(c) == Some(slot)),
            "{name}"
        );
    }
    let c = join_udp(&mut rig, &addr, "Cid");
    assert!(rig.run_until(400, |r| refusal_of(r, c).is_some()));
}

/// What a client of this build reads from a host announcing `hs`; the host seats nobody.
fn refused_by(hs: ss2_net::protocol::Handshake) -> String {
    refused_by_hosting(hs, MOD_HASH, Vec::new())
}

/// [`refused_by`] for a host that plays with the mods whose hash is `mods`, and says `told` of them.
fn refused_by_hosting(hs: ss2_net::protocol::Handshake, mods: u64, told: Vec<u8>) -> String {
    let t = UdpTransport::bind("127.0.0.1:0").unwrap();
    let port = t.local_addr().unwrap().port();
    let mut cfg = HostConfig::new(hs);
    cfg.max_players = MAX_PLAYERS;
    cfg.tick_hz = TICK_HZ;
    cfg.mod_hash = mods;
    cfg.mods = told;
    let host = HostRuntime::new(NetHostLink::new(HostEndpoint::new(t, cfg)));
    let mut rig = Rig::new(host, port);
    let addr = format!("127.0.0.1:{port}");
    let a = join_udp(&mut rig, &addr, "Ann");
    assert!(rig.run_until(400, |r| refusal_of(r, a).is_some()));
    assert!(rig.hg.seated.is_empty());
    ss2_ui::coop_addr::refused_text(&refusal_of(&rig, a).unwrap(), &addr)
}

/// T13-001b, T13-006: a host that plays with a mod does not seat a client without it, or with another version of it, and the
/// guest reads which mods it has on and what to do.
#[test]
fn a_host_with_a_mod_refuses_a_client_without_it() {
    let sam2 = hash_of_mods(&[("sam2renovation", 7)]);
    assert_ne!(sam2, MOD_HASH);
    assert_eq!(
        hash_of_mods(&[]),
        MOD_HASH,
        "no mod keeps the plain game's value"
    );
    assert_ne!(sam2, hash_of_mods(&[("insamnity2", 7)]));
    // The same id with other files (another version) is another game.
    assert_ne!(sam2, hash_of_mods(&[("sam2renovation", 8)]));
    assert_eq!(sam2, hash_of_mods(&[("sam2renovation", 7)]));
    assert_ne!(
        hash_of_mods(&[("a", 1), ("b", 2)]),
        hash_of_mods(&[("b", 2), ("a", 1)]),
        "the order of loading is part of the game"
    );
    let text = refused_by_hosting(handshake(), sam2, Vec::new());
    assert!(
        text.starts_with("Different mods: You have no mod on")
            && text.contains("Ask the host which mods are on"),
        "{text}"
    );
    // T13-006b: a host that says which it plays with is not asked for them.
    let mods = [("sam2renovation".to_owned(), "Renovation".to_owned(), 7)];
    let text = refused_by_hosting(handshake(), sam2, encode_mods(&mods));
    assert!(
        text.starts_with("Different mods: the host plays with Renovation, and you with no mods."),
        "{text}"
    );
}

/// T13-006b: the list survives the trip, a name is one short line whatever is in it, and made-up bytes are no list.
#[test]
fn the_hosts_mods_are_read_as_they_were_written() {
    let mods = vec![
        ("sam2renovation".to_owned(), "Renovation".to_owned(), 7),
        ("x".to_owned(), "Имя".to_owned(), u64::MAX),
    ];
    let bytes = encode_mods(&mods);
    assert_eq!(decode_mods(&bytes), Some(mods));
    assert_eq!(decode_mods(&encode_mods(&[])), Some(Vec::new()));
    for cut in 0..bytes.len() {
        assert_eq!(decode_mods(&bytes[..cut]), None, "{cut}");
    }
    let long = [("a\nb".to_owned(), "й".repeat(200), 1)];
    let read = decode_mods(&encode_mods(&long)).unwrap();
    assert_eq!((read[0].0.as_str(), read[0].1.len()), ("ab", 48));
}

#[test]
fn a_host_of_a_newer_build_is_refused_and_says_so() {
    let mut hs = handshake();
    hs.version.minor += 1;
    let text = refused_by(hs);
    assert!(
        text.starts_with("Different version: the host is newer")
            && text.ends_with("Update this game"),
        "{text}"
    );
}

#[test]
fn a_host_from_before_the_wire_number_is_refused_as_older() {
    let mut hs = handshake();
    hs.version = ProtocolVersion::new(0, 1);
    let text = refused_by(hs);
    assert!(
        text.starts_with("Different version: the host is older"),
        "{text}"
    );
}

/// The other direction: the host refuses an older and a newer client with a version mismatch naming its own version,
/// which every build (the ones before T08-080 too) reads.
#[test]
fn a_client_of_another_build_is_refused_by_the_host() {
    use ss2_net::session::{
        ClientConfig as SessionClientConfig, RefuseReason, ServerConfig, SessionClient,
        SessionServer,
    };
    let ours = handshake();
    for minor in [1, ours.version.minor + 1] {
        let mut theirs = ours;
        theirs.version.minor = minor;
        let mut server = SessionServer::new(ServerConfig::new(ours));
        let mut client = SessionClient::new(SessionClientConfig::new(theirs, "Ann"));
        let mut refused = false;
        for hello in client.start(0) {
            for out in server.handle(PeerId(1), hello, 0) {
                refused = out.message
                    == ss2_net::session::Message::Refused(RefuseReason::VersionMismatch {
                        server: ours.version,
                    });
                client.handle(out.message, 0);
            }
        }
        assert!(refused, "0.{minor}");
        assert_eq!(server.connected(), 0);
        let text = client.refusal_text().unwrap();
        let side = if minor < ours.version.minor {
            "the server is newer"
        } else {
            "the server is older"
        };
        assert!(text.starts_with(side), "{text}");
    }
}

#[test]
fn a_host_that_says_goodbye_ends_the_client_at_once() {
    let mut rig = udp_rig();
    let addr = format!("127.0.0.1:{}", rig.port);
    let a = join_udp(&mut rig, &addr, "Ann");
    assert!(rig.run_until(400, |r| r.connected(a) == Some(1)));
    rig.host.shutdown(rig.now);
    rig.host_gone = true;
    rig.run(60);
    let ConnState::Lost(why) = rig.clients[a].rt.state() else {
        panic!("{:?}", rig.clients[a].rt.state())
    };
    assert_eq!(
        ss2_ui::coop_addr::lost_text(why),
        "The host stopped the game"
    );
}

#[test]
fn a_host_that_vanishes_is_given_up_after_the_idle_time_and_the_tries() {
    let mut rig = udp_rig();
    let addr = format!("127.0.0.1:{}", rig.port);
    let a = join_udp(&mut rig, &addr, "Ann");
    assert!(rig.run_until(400, |r| r.connected(a) == Some(1)));
    rig.run(60);
    rig.host_gone = true;
    let gone_at = rig.now;
    // Within the idle time the client is still waiting; the banner says it is reconnecting.
    rig.jump(5_000_000);
    assert_eq!(rig.connected(a), Some(1));
    let end = gone_at + 90_000_000;
    while rig.now < end && rig.connected(a).is_some() {
        rig.step(0.0, 250_000);
    }
    let ConnState::Lost(why) = rig.clients[a].rt.state() else {
        panic!("{:?}", rig.clients[a].rt.state())
    };
    // T08-114: as long as a host that is only cut off keeps the seat.
    let waited = (rig.now - gone_at) / 1_000_000;
    assert!((65..75).contains(&waited), "{waited} s");
    assert!(ss2_ui::coop_addr::lost_text(why).starts_with("Lost the host"));
}

/// A host, and Ann connected to it over a line that stands still while the cell says so.
fn blackout_rig() -> (Rig<Blackout>, usize, std::rc::Rc<std::cell::Cell<bool>>) {
    let mut rig: Rig<Blackout> = {
        let t = UdpTransport::bind("127.0.0.1:0").unwrap();
        let port2 = t.local_addr().unwrap().port();
        let never = std::rc::Rc::new(std::cell::Cell::new(false));
        let mut cfg = HostConfig::new(handshake());
        cfg.max_players = MAX_PLAYERS;
        cfg.tick_hz = TICK_HZ;
        cfg.mod_hash = MOD_HASH;
        let h = HostRuntime::new(NetHostLink::new(HostEndpoint::new(
            Blackout {
                inner: t,
                down: never,
            },
            cfg,
        )));
        Rig::new(h, port2)
    };
    let down = std::rc::Rc::new(std::cell::Cell::new(false));
    let remote: SocketAddr = format!("127.0.0.1:{}", rig.port).parse().unwrap();
    let mut t = client_socket(remote).unwrap();
    let server = t.connect_to(remote);
    let rt = client_over(
        Blackout {
            inner: t,
            down: down.clone(),
        },
        server,
        "Ann",
        rig.now,
    );
    let a = rig.push_client(rt);
    assert!(rig.run_until(400, |r| r.connected(a) == Some(1)));
    (rig, a, down)
}

#[test]
fn a_network_that_drops_for_a_while_comes_back_by_itself() {
    for seconds in [5_u64, 14] {
        let (mut rig, a, down) = blackout_rig();
        rig.run(120);
        let before = rig.clients[a].g.snapshots.len();
        down.set(true);
        rig.jump(seconds * 1_000_000);
        assert!(
            !matches!(
                rig.clients[a].rt.state(),
                ConnState::Lost(_) | ConnState::Refused(_)
            ),
            "it keeps trying and says nothing final"
        );
        down.set(false);
        assert!(
            rig.run_until(900, |r| r.connected(a) == Some(1)
                && r.clients[a].g.snapshots.len() > before + 10),
            "{seconds} s: back without the player doing anything: {:?}",
            rig.clients[a].rt.state()
        );
        assert_eq!(rig.hg.added, 1, "the same seat, not a new player");
    }
}

/// T08-189: a line that stood still brings all events of the time at once. What is a mere sound or spark of then is not played.
#[test]
fn what_was_to_hear_while_the_line_stood_still_is_not_heard_all_at_once() {
    let sound = |name: &str| {
        NetEvent::Sound {
            name: name.into(),
            at: ss2_core::math::Vec3::ZERO,
        }
        .encode()
    };
    let (mut rig, a, down) = blackout_rig();
    rig.run(120);
    down.set(true);
    let word = NetEvent::Message("the gate is open".into()).encode();
    rig.hg.events.extend([sound("old"), word.clone()]);
    rig.run(240);
    rig.hg.events.push(sound("new"));
    down.set(false);
    assert!(
        rig.run_until(300, |r| r.clients[a].g.events.contains(&sound("new"))),
        "what is to hear now is heard"
    );
    let heard = &rig.clients[a].g.events;
    assert!(heard.contains(&word), "what matters comes late");
    assert!(!heard.contains(&sound("old")), "four seconds later");
}

// ---- T08-013b: joining a running game --------------------------------------------------------------------------------

/// A client whose game is still loading the level: its connection lives, its game applies nothing.
fn join_loading(rig: &mut Rig<UdpTransport>, addr: &str, name: &str) -> usize {
    let i = join_udp(rig, addr, name);
    rig.clients[i].loading = true;
    i
}

/// The loading ends: the game is built and follows the announced level (what `CoopApp::level_started` does).
fn finish_loading<T: Transport>(rig: &mut Rig<T>, i: usize) {
    let c = &mut rig.clients[i];
    c.loading = false;
    c.rt.rebind(&mut c.g);
}

#[test]
fn a_joiner_mid_level_gets_no_stream_while_it_loads_and_a_whole_world_when_ready() {
    let mut rig = udp_rig();
    let addr = format!("127.0.0.1:{}", rig.port);
    let a = join_udp(&mut rig, &addr, "Ann");
    assert!(rig.run_until(400, |r| r.connected(a) == Some(1)));
    finish_loading(&mut rig, a);
    assert!(rig.run_until(300, |r| r.clients[a].g.snapshots.len() > 10));
    assert_eq!(
        rig.hg.resynced,
        [1],
        "Ann's stream started when she was ready"
    );

    // Bob joins the running game; his game takes 3 s to load.
    let b = join_loading(&mut rig, &addr, "Bob");
    assert!(rig.run_until(400, |r| r.connected(b) == Some(2)));
    let a_before = rig.clients[a].g.snapshots.len();
    rig.run(180);
    assert_eq!(rig.host.loading().collect::<Vec<_>>(), [2]);
    assert!(
        !rig.hg.sent.borrow().iter().any(|(v, _)| *v == 2),
        "not one snapshot was made for a loading joiner"
    );
    assert!(
        rig.hg.protected > 100,
        "his body was kept safe: {}",
        rig.hg.protected
    );
    assert!(rig.clients[b].g.snapshots.is_empty());
    assert!(
        rig.clients[a].g.snapshots.len() > a_before + 60,
        "the others' stream goes on"
    );

    // His game is built: he says so, and gets the whole world at once.
    finish_loading(&mut rig, b);
    assert!(
        rig.run_until(300, |r| !r.clients[b].g.snapshots.is_empty()),
        "the first snapshot arrives after he is ready"
    );
    assert_eq!(rig.hg.resynced, [1, 2]);
    assert_eq!(rig.host.loading().count(), 0);
    assert_eq!(
        rig.hg.unsynced.get(),
        0,
        "nothing was streamed before a seat was ready"
    );
    // The first thing he applied is a snapshot the host made after he was ready: a whole one (a new baseline).
    let first = &rig.clients[b].g.snapshots[0];
    assert_eq!(first.2.len(), BLOB);
    rig.run(120);
    check_streams(&rig, b, 2);
}

fn slow_link() -> LinkConfig {
    LinkConfig {
        latency_us: 20_000,
        bandwidth_bytes_per_sec: Some(120_000),
        queue_limit_bytes: 400_000,
        ..LinkConfig::default()
    }
}

/// A host and an ordinary client over perfect `Impaired` sockets, and a joiner behind a slow link.
fn slow_rig(world: usize) -> (Rig<Impaired<UdpTransport>>, usize) {
    let t = UdpTransport::bind("127.0.0.1:0").unwrap();
    let port = t.local_addr().unwrap().port();
    let host = host_over(Impaired::new(t, LinkConfig::default(), 1));
    let mut rig = Rig::new(host, port);
    rig.hg.blob = world;
    let (a, _) = (join_with(&mut rig, "Ann", LinkConfig::default(), 2), ());
    assert!(rig.run_until(400, |r| r.connected(a) == Some(1)));
    finish_loading(&mut rig, a);
    assert!(rig.run_until(600, |r| r.clients[a].g.snapshots.len() > 10));
    (rig, a)
}

fn join_with(
    rig: &mut Rig<Impaired<UdpTransport>>,
    name: &str,
    cfg: LinkConfig,
    seed: u64,
) -> usize {
    let remote: SocketAddr = format!("127.0.0.1:{}", rig.port).parse().unwrap();
    let mut t = client_socket(remote).unwrap();
    let server = t.connect_to(remote);
    let rt = client_over(Impaired::new(t, cfg, seed), server, name, rig.now);
    rig.push_client(rt)
}

#[test]
fn a_joiner_on_a_slow_link_does_not_stall_the_others() {
    // A 60 kB world: 15 times what a snapshot of the steady stream costs, to a joiner who can take 120 kB/s.
    let (mut rig, a) = slow_rig(60_000);
    let n0 = rig.clients[a].g.snapshots.len();
    rig.run(120);
    let steady = rig.clients[a].g.snapshots.len() - n0;
    let b = join_with(&mut rig, "Bob", slow_link(), 3);
    assert!(rig.run_until(600, |r| r.connected(b) == Some(2)));
    finish_loading(&mut rig, b);
    let n1 = rig.clients[a].g.snapshots.len();
    let steps0 = rig.hg.steps;
    let got = rig.run_until(1500, |r| !r.clients[b].g.snapshots.is_empty());
    let frames_taken = (rig.hg.steps - steps0) as usize;
    assert!(got, "the slow joiner gets the world in the end");
    assert!(frames_taken > 30, "it took a while: {frames_taken} ticks");
    // The world he got is whole and exactly the host's.
    assert_eq!(rig.clients[b].g.snapshots[0].2.len(), 60_000);
    // Ann's stream, over the same stretch of time, was at the pace it had before (within a fifth).
    let during = rig.clients[a].g.snapshots.len() - n1;
    let expected = steady * frames_taken / 120;
    assert!(
        during * 5 >= expected * 4,
        "Ann got {during} snapshots in {frames_taken} ticks, {expected} expected"
    );
    // The host never fell behind: one step per frame.
    assert!(rig.hg.steps >= steps0 + frames_taken as u32);
}

#[test]
fn a_joiner_that_drops_mid_transfer_leaves_the_host_and_the_others_alone() {
    let (mut rig, a) = slow_rig(60_000);
    let b = join_with(&mut rig, "Bob", slow_link(), 3);
    assert!(rig.run_until(600, |r| r.connected(b) == Some(2)));
    finish_loading(&mut rig, b);
    // The transfer is on its way (the host has started his whole snapshot), then Bob's machine goes dark.
    assert!(rig.run_until(300, |r| r.hg.resynced.contains(&2)));
    rig.run(5);
    assert!(rig.clients[b].g.snapshots.is_empty(), "not there yet");
    rig.clients[b].paused = true;
    let n = rig.clients[a].g.snapshots.len();
    let steps = rig.hg.steps;
    rig.run(180);
    assert_eq!(rig.hg.steps, steps + 180, "the host steps every frame");
    assert!(
        rig.clients[a].g.snapshots.len() > n + 60,
        "Ann's stream is untouched"
    );
    // Silent for 10 s, the seat is held for 60 s more and then free.
    rig.jump(75_000_000);
    assert_eq!(rig.hg.left, [2]);
    assert_eq!(rig.hg.seated, [1]);
    let m = rig.clients[a].g.snapshots.len();
    rig.run(120);
    assert!(rig.clients[a].g.snapshots.len() > m + 40);
    // A newcomer takes the free seat and is served the same way.
    let c = join_with(&mut rig, "Cid", LinkConfig::default(), 5);
    assert!(rig.run_until(600, |r| r.connected(c) == Some(2)));
    finish_loading(&mut rig, c);
    assert!(rig.run_until(600, |r| !r.clients[c].g.snapshots.is_empty()));
}

/// What a player of [`live_server`] does who does not stand still (`SS2_LIVE_PLAY`): walks a curve of his own, jumps now and then,
/// fires half of the time and comes back when he dies.
fn wandering(who: usize, seconds: f32) -> NetInput {
    let turn = 0.5 + 0.15 * who as f32;
    let beat = (seconds * 2.0) as usize + who;
    let mut buttons = 0;
    if beat % 4 < 2 {
        buttons |= ss2_game::coop::held::FIRE;
    }
    if beat.is_multiple_of(7) {
        buttons |= ss2_game::coop::held::JUMP;
    }
    NetInput {
        movement: [0, 0, 127],
        yaw: who as f32 + seconds * turn,
        buttons,
        pressed: if beat.is_multiple_of(8) {
            ss2_game::coop::pressed::RESPAWN
        } else {
            0
        },
        ..NetInput::default()
    }
}

/// A tool, not a check (T08-124, `docs/DEDICATED_SERVER.md`): `SS2_LIVE_CLIENTS` players (2) without a window join a server that
/// really runs, stand still for `SS2_LIVE_SECS` seconds (30), or walk and shoot with `SS2_LIVE_PLAY=1`, and say how that went. They
/// leave at once when somebody else is there, unless `SS2_LIVE_OTHERS=1` says that this is meant to be; then `SS2_LIVE_NAME` gives
/// them other names than `Test1` and on. `SS2_LIVE_PASSWORD` is the server's password (T08-200). `SS2_LIVE=tcp://HOST:PORT` comes through a tunnel.
#[test]
#[ignore = "joins the server named by SS2_LIVE"]
fn live_server() {
    let Ok(addr) = std::env::var("SS2_LIVE") else {
        eprintln!("SKIPPED (SS2_LIVE=ADDRESS:PORT names no server)");
        return;
    };
    let number = |key: &str, or: u64| {
        let said = std::env::var(key).ok();
        said.and_then(|s| s.parse().ok()).unwrap_or(or)
    };
    let secs = number("SS2_LIVE_SECS", 30);
    let count = number("SS2_LIVE_CLIENTS", 2) as usize;
    let play = number("SS2_LIVE_PLAY", 0) == 1;
    let others = number("SS2_LIVE_OTHERS", 0) == 1;
    let name = std::env::var("SS2_LIVE_NAME").unwrap_or_else(|_| "Test".to_owned());
    let password = std::env::var("SS2_LIVE_PASSWORD").unwrap_or_default();
    let start = std::time::Instant::now();
    let now = || u64::try_from(start.elapsed().as_micros()).unwrap();
    struct Guest {
        rt: ClientRuntime<NetClientLink<AppTransport>>,
        game: FakeReplica,
        joined: Option<u64>,
        got_at: u64,
        longest_wait: u64,
        waited_at: u64,
        /// Until when he loads the host's next level.
        loads_until: Option<u64>,
    }
    let mut guests: Vec<Guest> = (1..=count)
        .map(|n| Guest {
            rt: app_client(&addr, &format!("{name}{n}"), &password, now()).unwrap(),
            game: FakeReplica::default(),
            joined: None,
            got_at: 0,
            longest_wait: 0,
            waited_at: 0,
            loads_until: None,
        })
        .collect();
    let mut last = now();
    let mut alone = true;
    while alone && start.elapsed().as_secs() < secs {
        std::thread::sleep(Duration::from_millis(15));
        let n = now();
        for (i, guest) in guests.iter_mut().enumerate() {
            // The others wait until the first one knows that nobody else is there.
            if i > 0 && n < 5_000_000 {
                continue;
            }
            // The host went to another level: a while of loading, as on a real machine, then a new game.
            if guest.joined.is_some() && guest.rt.pending_level().is_some() {
                if n < *guest.loads_until.get_or_insert(n + 3_000_000) {
                    guest.rt.idle(n);
                    continue;
                }
                guest.loads_until = None;
                let level = guest.rt.pending_level().map(|a| a.level.clone());
                println!("LIVE {} s: guest {i} has loaded {level:?}", n / 1_000_000);
                guest.rt.rebind(&mut guest.game);
            }
            let before = guest.game.snapshots.len();
            let input = if play {
                wandering(i, n as f32 / 1e6)
            } else {
                NetInput::default()
            };
            let dt = (n - last) as f32 / 1e6;
            guest.rt.frame(&mut guest.game, &input, dt, n);
            if let (None, ConnState::Connected(slot)) = (guest.joined, guest.rt.state()) {
                guest.joined = Some(n);
                if !others && (usize::from(slot.0) > count || (i == 0 && slot.0 != 1)) {
                    println!("LIVE somebody else is playing: leaving");
                    alone = false;
                    break;
                }
            }
            if guest.game.snapshots.len() > before {
                if guest.got_at > 0 && n - guest.got_at > guest.longest_wait {
                    (guest.longest_wait, guest.waited_at) = (n - guest.got_at, n);
                }
                guest.got_at = n;
            }
        }
        last = n;
    }
    for guest in &guests {
        let (rt, game) = (&guest.rt, &guest.game);
        let tick = |s: Option<&(u32, u32, Vec<u8>)>| s.map_or(0, |s| s.0);
        let bytes: usize = game.snapshots.iter().map(|s| s.2.len()).sum();
        println!(
            "LIVE {:?} joined after {:?} ms, {} snapshots of {} bytes over {} host ticks, longest wait {} ms (over after {} s), {} events, level {:?}",
            rt.state(),
            guest.joined.map(|j| j / 1000),
            game.snapshots.len(),
            bytes / game.snapshots.len().max(1),
            tick(game.snapshots.last()) - tick(game.snapshots.first()),
            guest.longest_wait / 1000,
            guest.waited_at / 1_000_000,
            game.events.len(),
            rt.announced().map(|a| a.level.clone())
        );
    }
    // With a goodbye: the seat of a guest that only falls silent is kept for a minute, and the others see them stand there.
    for guest in &mut guests {
        guest.rt.disconnect();
    }
}
