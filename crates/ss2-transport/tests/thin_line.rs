//! T08-142: a line that carries less than the snapshots of a fight take.

use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;

use ss2_net::netsim::LinkConfig;
use ss2_net::protocol::{Handshake, ProtocolVersion};
use ss2_net::session::PeerId;
use ss2_transport::{
    ClientConfig, ClientEndpoint, ClientEvent, HostConfig, HostEndpoint, Impaired, LoopbackNet,
    LoopbackTransport, Transport, TransportError,
};

const STEP: u64 = 16_667;

fn hs() -> Handshake {
    Handshake {
        version: ProtocolVersion::new(1, 0),
        schema_hash: 7,
    }
}

/// The world of snapshot `n`: 8 kB, of which `moving` bytes in groups of 32 are others in every snapshot.
fn world(n: u32, moving: usize) -> Vec<u8> {
    let mut b: Vec<u8> = (0..8_000u32).map(|i| (i % 251) as u8).collect();
    for k in 0..moving / 32 {
        for j in 0..32 {
            let v =
                (n.wrapping_mul(31).wrapping_add((k * 7 + j) as u32)).wrapping_mul(2_654_435_761);
            b[k * 80 + j] = (v >> 24) as u8;
        }
    }
    b
}

/// What a player saw in one part of the game: how old the world he had was (milliseconds, the median, the 99th of a hundred, the
/// oldest), how many snapshots came a second, and how long he waited for one.
#[derive(Debug)]
struct Seen {
    age_ms: [u64; 3],
    a_second: usize,
    /// The time between two that arrived.
    gap_ms: [u64; 3],
}

/// Ten seconds of calm, ten of a fight in which `fight` bytes of the world change in every snapshot, and ten of calm (and before
/// that ten nobody counts).
fn play(link: LinkConfig, fight: usize) -> Vec<Seen> {
    let net = LoopbackNet::new();
    let (ht, ct) = (net.node(), net.node());
    let server = ht.peer_id();
    let mut host = HostEndpoint::new(
        Impaired::asymmetric(
            ht,
            link.clone(),
            LinkConfig {
                bandwidth_bytes_per_sec: None,
                ..link
            },
            5,
        ),
        HostConfig::new(hs()),
    );
    let mut client = ClientEndpoint::connect(ct, server, ClientConfig::new(hs(), "Sam"), 0);
    let mut now = 0;
    let mut newest = 0;
    let mut parts = Vec::new();
    for part in 0..4u32 {
        let moving = if part == 2 { fight } else { 200 };
        let (mut ages, mut came, mut gaps, mut last) = (Vec::new(), 0, Vec::new(), now);
        for step in part * 600..(part + 1) * 600 {
            now += STEP;
            host.set_tick(step);
            let _ = host.poll(now);
            for e in client.poll(now) {
                if let ClientEvent::Snapshot { tick, .. } = e {
                    newest = tick;
                    came += 1;
                    gaps.push((now - last) / 1000);
                    last = now;
                }
            }
            ages.push(u64::from(step - newest) * STEP / 1000);
            if step % 2 == 0 {
                host.send_snapshot(1, step, 0, &world(step / 2, moving));
            }
            if step % 4 == 0 {
                host.send_event(&[7; 60]);
            }
            host.flush(now);
            client.flush(now);
        }
        ages.sort_unstable();
        gaps.sort_unstable();
        parts.push(Seen {
            age_ms: [300, 594, 599].map(|i| ages[i]),
            a_second: came / 10,
            gap_ms: [500, 950, 1000].map(|i| gaps[(gaps.len() - 1) * i / 1000]),
        });
    }
    parts.remove(0);
    parts
}

/// A fight that needs 70 kB a second on a line that carries 40: the player had a world two seconds old, and with a big queue
/// was six seconds behind for a while after it.
#[test]
fn a_thin_line_gets_fewer_snapshots_and_not_late_ones() {
    for (ms, queue) in [(25, 64_000), (25, 256_000), (90, 64_000)] {
        let seen = play(
            LinkConfig {
                latency_us: ms * 1000,
                bandwidth_bytes_per_sec: Some(40_000),
                queue_limit_bytes: queue,
                ..LinkConfig::default()
            },
            2000,
        );
        println!("{ms} ms, queue {queue}: {seen:?}");
        let [before, fight, after] = &seen[..] else {
            panic!("three parts");
        };
        assert!(before.a_second >= 29, "{before:?}");
        assert!(fight.age_ms[0] <= 350 + ms, "{fight:?}");
        assert!(fight.age_ms[1] <= 700, "{fight:?}");
        assert!(fight.a_second >= 14, "{fight:?}");
        assert!(fight.gap_ms[1] <= 100, "an even stream: {fight:?}");
        assert!(after.a_second >= 28, "{after:?}");
        assert!(after.age_ms[0] <= before.age_ms[0] + 20, "{after:?}");
    }
}

/// Jitter and loss are no full line.
#[test]
fn a_line_with_room_is_sent_everything() {
    for (ms, jitter, loss_ppm) in [(1, 0, 0), (20, 30, 0), (60, 60, 0), (150, 30, 5_000)] {
        let seen = play(
            LinkConfig {
                latency_us: ms * 1000,
                jitter_us: jitter * 1000,
                loss_ppm,
                ..LinkConfig::default()
            },
            2000,
        );
        println!("{ms} ms, jitter {jitter}, loss {loss_ppm}: {seen:?}");
        for part in &seen {
            // (One that another overtakes is dropped: that is why some are missing.)
            assert!(part.a_second >= 25 && part.gap_ms[2] <= 100, "{part:?}");
        }
    }
}

/// A line without a limit whose way can become longer.
struct Way {
    inner: LoopbackTransport,
    late_us: Rc<Cell<u64>>,
    now_us: u64,
    waiting: VecDeque<(u64, PeerId, Vec<u8>)>,
}

impl Transport for Way {
    fn send(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), TransportError> {
        let at = self.now_us + self.late_us.get();
        self.waiting.push_back((at, to, bytes.to_vec()));
        Ok(())
    }
    fn recv(&mut self) -> Option<(PeerId, Vec<u8>)> {
        self.inner.recv()
    }
    fn forget(&mut self, peer: PeerId) {
        self.inner.forget(peer);
    }
    fn advance(&mut self, now_us: u64) {
        self.now_us = now_us;
        while self.waiting.front().is_some_and(|w| w.0 <= now_us) {
            let (_, to, bytes) = self.waiting.pop_front().unwrap();
            let _ = self.inner.send(to, &bytes);
        }
    }
}

/// The snapshots that arrived in each second when the way becomes `later_ms` longer after the first five.
fn on_a_way_that_becomes_longer(later_ms: u64) -> Vec<u32> {
    let net = LoopbackNet::new();
    let (ht, ct) = (net.node(), net.node());
    let server = ht.peer_id();
    let late_us = Rc::new(Cell::new(20_000));
    let way = Way {
        inner: ht,
        late_us: late_us.clone(),
        now_us: 0,
        waiting: VecDeque::new(),
    };
    let mut host = HostEndpoint::new(way, HostConfig::new(hs()));
    let mut client = ClientEndpoint::connect(ct, server, ClientConfig::new(hs(), "Sam"), 0);
    let mut came = vec![0; 30];
    for step in 0..30 * 60u32 {
        let now = u64::from(step) * STEP;
        if step == 300 {
            late_us.set(20_000 + later_ms * 1000);
        }
        host.set_tick(step);
        let _ = host.poll(now);
        for e in client.poll(now) {
            if let ClientEvent::Snapshot { .. } = e {
                came[(step / 60) as usize] += 1;
            }
        }
        if step % 2 == 0 {
            host.send_snapshot(1, step, 0, &world(step / 2, 200));
        }
        host.flush(now);
        client.flush(now);
    }
    came
}

/// Who goes from Wi-Fi to mobile data has a longer way and no full line: he is sent less for a moment only.
#[test]
fn a_longer_way_is_not_taken_for_a_full_line() {
    for later_ms in [100, 300, 600] {
        let came = on_a_way_that_becomes_longer(later_ms);
        println!("{later_ms} ms longer: {came:?}");
        assert!(came[14..].iter().all(|n| *n >= 28), "{came:?}");
    }
}

/// What a full line loses did not fit. Every event went out three times then, the line got fuller, and at 20 kB a second a
/// player waited nine seconds for a snapshot.
#[test]
fn a_full_line_is_not_filled_with_repeated_events() {
    let net = LoopbackNet::new();
    let (ht, ct) = (net.node(), net.node());
    let server = ht.peer_id();
    let up = LinkConfig {
        latency_us: 25_000,
        ..LinkConfig::default()
    };
    let down = LinkConfig {
        bandwidth_bytes_per_sec: Some(20_000),
        queue_limit_bytes: 64_000,
        ..up.clone()
    };
    let mut host = HostEndpoint::new(Impaired::asymmetric(ht, down, up, 5), HostConfig::new(hs()));
    let mut client = ClientEndpoint::connect(ct, server, ClientConfig::new(hs(), "Sam"), 0);
    let (mut now, mut last, mut longest_ms, mut came, mut events) = (0, 0, 0, 0, 0);
    for step in 0..2400u32 {
        now += STEP;
        host.set_tick(step);
        let _ = host.poll(now);
        for e in client.poll(now) {
            match e {
                ClientEvent::Snapshot { .. } => {
                    came += 1;
                    longest_ms = longest_ms.max((now - last) / 1000);
                    last = now;
                }
                ClientEvent::Event { .. } => events += 1,
                _ => {}
            }
        }
        if step % 2 == 0 {
            host.send_snapshot(1, step, 0, &world(step / 2, 2000));
        }
        host.send_event(&[7; 60]);
        host.flush(now);
        client.flush(now);
    }
    let whole = host.stats().full_snapshots;
    println!("{came} came, {longest_ms} ms apart at most, {whole} whole; {events} events");
    assert!(longest_ms <= 1000 && came >= 200, "{came}, {longest_ms} ms");
    assert!(whole <= 2, "{whole} whole ones");
    assert!(events >= 2300, "{events} events");
}
