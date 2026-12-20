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
        let mut b: Vec<u8> = (0..BLOB)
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
}

struct Rig<T: Transport> {
    host: HostRuntime<NetHostLink<T>>,
    hg: FakeHost,
    clients: Vec<Client<T>>,
    now: u64,
    port: u16,
}

impl<T: Transport> Rig<T> {
    fn new(host: HostRuntime<NetHostLink<T>>, port: u16) -> Self {
        Self {
            host,
            hg: FakeHost::default(),
            clients: Vec::new(),
            now: 0,
            port,
        }
    }

    fn push_client(&mut self, rt: ClientRuntime<NetClientLink<T>>) -> usize {
        self.clients.push(Client {
            rt,
            g: FakeReplica::default(),
            yaw: 0.0,
            paused: false,
        });
        self.clients.len() - 1
    }

    /// One frame of everybody; `dt` is the game time that passes.
    fn step(&mut self, dt: f32, advance_us: u64) {
        self.now += advance_us;
        std::thread::sleep(Duration::from_millis(1));
        self.host
            .frame(&mut self.hg, &NetInput::default(), dt, self.now);
        for c in &mut self.clients {
            if !c.paused {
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
    let host = udp_host(0, LEVEL).unwrap();
    let port = host
        .link()
        .endpoint()
        .transport()
        .local_addr()
        .unwrap()
        .port();
    Rig::new(host, port)
}

fn join_udp(rig: &mut Rig<UdpTransport>, addr: &str, name: &str, level: &str) -> usize {
    let rt = udp_client(addr, name, level, rig.now).unwrap();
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
    let host = host_over(Impaired::new(t, lossy(), seed), LEVEL);
    Rig::new(host, port)
}

fn join_impaired(rig: &mut Rig<Impaired<UdpTransport>>, name: &str, seed: u64) -> usize {
    let remote: SocketAddr = format!("127.0.0.1:{}", rig.port).parse().unwrap();
    let mut t = UdpTransport::bind_for(remote).unwrap();
    let server = t.connect_to(remote);
    let rt = client_over(
        Impaired::new(t, lossy(), seed),
        server,
        name,
        LEVEL,
        rig.now,
    );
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
        assert_eq!(bytes.len(), BLOB);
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
    let i = join_udp(&mut rig, &addr, "Ann", LEVEL);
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
    let i = join_udp(&mut rig, &addr, "Ann", LEVEL);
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
        let e = udp_client(bad, "x", LEVEL, 0).err().expect(bad);
        assert!(e.contains("--connect"), "{e}");
    }
}

#[test]
fn a_client_on_another_level_is_refused_over_a_socket() {
    let mut rig = udp_rig();
    let addr = format!("127.0.0.1:{}", rig.port);
    let i = join_udp(&mut rig, &addr, "Bob", "other_level");
    assert!(rig.run_until(400, |r| matches!(
        r.clients[i].rt.state(),
        ConnState::Refused(_)
    )));
    assert!(rig.hg.seated.is_empty());
}

#[test]
fn a_second_client_gets_the_second_seat() {
    let mut rig = udp_rig();
    let addr = format!("127.0.0.1:{}", rig.port);
    let a = join_udp(&mut rig, &addr, "Ann", LEVEL);
    assert!(rig.run_until(400, |r| r.connected(a) == Some(1)));
    let b = join_udp(&mut rig, &addr, "Bob", LEVEL);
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
    let a = join_udp(&mut rig, &addr, "Ann", LEVEL);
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
    let a = join_udp(&mut rig, &addr, "Ann", LEVEL);
    assert!(rig.run_until(400, |r| r.connected(a) == Some(1)));
    rig.clients[a].paused = true;
    // 10 s idle, then the 60 s hold.
    rig.jump(75_000_000);
    assert_eq!(rig.hg.left, [1]);
    assert!(rig.hg.seated.is_empty());
    // A newcomer takes a seat again.
    let b = join_udp(&mut rig, &addr, "Bob", LEVEL);
    assert!(rig.run_until(400, |r| r.connected(b).is_some()));
}

#[test]
fn a_client_that_leaves_on_purpose_frees_its_seat_at_once() {
    let mut rig = udp_rig();
    let addr = format!("127.0.0.1:{}", rig.port);
    let a = join_udp(&mut rig, &addr, "Ann", LEVEL);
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
fn over_a_lossy_link_a_refused_client_is_told_and_a_second_one_is_seated() {
    let mut rig = impaired_rig(3);
    let bad = {
        let remote: SocketAddr = format!("127.0.0.1:{}", rig.port).parse().unwrap();
        let mut t = UdpTransport::bind_for(remote).unwrap();
        let server = t.connect_to(remote);
        let rt = client_over(
            Impaired::new(t, lossy(), 5),
            server,
            "Bob",
            "other",
            rig.now,
        );
        rig.push_client(rt)
    };
    let a = join_impaired(&mut rig, "Ann", 9);
    let b = join_impaired(&mut rig, "Cy", 13);
    assert!(rig.run_until(2500, |r| {
        matches!(r.clients[bad].rt.state(), ConnState::Refused(_))
            && r.connected(a).is_some()
            && r.connected(b).is_some()
    }));
    let mut seats = [rig.connected(a).unwrap(), rig.connected(b).unwrap()];
    seats.sort_unstable();
    assert_eq!(seats, [1, 2]);
}
