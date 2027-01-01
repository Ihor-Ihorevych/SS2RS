//! The snapshot stream over a bad link: deltas, lost baselines, reconnecting to the same seat.

use std::cell::Cell;
use std::rc::Rc;

use ss2_net::netsim::LinkConfig;
use ss2_net::protocol::{Handshake, ProtocolVersion};
use ss2_net::session::PeerId;
use ss2_transport::{
    ClientConfig, ClientEndpoint, ClientEvent, HostConfig, HostEndpoint, HostEvent, Impaired,
    Impairment, LoopbackNet, LoopbackTransport, Transport, TransportError,
    wire::{self, Wire},
};

const STEP: u64 = 16_667;
const BLOB: usize = 20_000;

fn hs() -> Handshake {
    Handshake {
        version: ProtocolVersion::new(1, 0),
        schema_hash: 7,
    }
}

/// A transport that can be switched to drop everything it sends.
struct Gate {
    inner: LoopbackTransport,
    blackout: Rc<Cell<bool>>,
}

impl Transport for Gate {
    fn send(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), TransportError> {
        if self.blackout.get() {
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

/// A blob that changes a little every tick, deterministically.
fn blob(tick: u32) -> Vec<u8> {
    let mut b: Vec<u8> = (0..BLOB as u32).map(|i| (i * 7 % 253) as u8).collect();
    for t in 0..=tick {
        for k in 0..12u32 {
            let at = ((t * 7919 + k * 1543) as usize) % BLOB;
            b[at] = b[at].wrapping_add(1 + (t % 5) as u8);
        }
    }
    b
}

/// The line of a guest whose game is of a version before T08-168: it never says what it understands.
struct Older<T>(T, bool);

impl<T: Transport> Transport for Older<T> {
    fn send(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), TransportError> {
        if self.1
            && matches!(
                wire::decode(bytes),
                Ok(Wire::Can { .. } | Wire::Word { .. })
            )
        {
            return Ok(());
        }
        self.0.send(to, bytes)
    }
    fn recv(&mut self) -> Option<(PeerId, Vec<u8>)> {
        let got = self.0.recv()?;
        let msg = wire::decode(&got.1);
        if let (true, Ok(Wire::Snapshot { moved, .. })) = (self.1, &msg) {
            assert!(!moved, "an older game cannot read it");
        }
        if self.1 {
            assert!(!matches!(msg, Ok(Wire::Word { .. })), "nor this");
        }
        Some(got)
    }
    fn forget(&mut self, peer: PeerId) {
        self.0.forget(peer);
    }
}

struct Rig<H: Transport, C: Transport> {
    host: HostEndpoint<H>,
    client: ClientEndpoint<C>,
    now: u64,
    host_events: Vec<HostEvent>,
    client_events: Vec<ClientEvent>,
}

impl<H: Transport, C: Transport> Rig<H, C> {
    fn step(&mut self) {
        self.now += STEP;
        self.host_events.extend(self.host.poll(self.now));
        self.client_events.extend(self.client.poll(self.now));
        self.host.flush(self.now);
        self.client.flush(self.now);
    }
}

fn rig(imp: Impairment) -> Rig<LoopbackTransport, LoopbackTransport> {
    let net = LoopbackNet::with_impairment(imp);
    let (ht, ct) = (net.node(), net.node());
    let server = ht.peer_id();
    Rig {
        host: HostEndpoint::new(ht, HostConfig::new(hs())),
        client: ClientEndpoint::connect(ct, server, ClientConfig::new(hs(), "Sam"), 0),
        now: 0,
        host_events: Vec::new(),
        client_events: Vec::new(),
    }
}

fn snapshots(ev: &[ClientEvent]) -> Vec<(u32, &Vec<u8>)> {
    ev.iter()
        .filter_map(|e| match e {
            ClientEvent::Snapshot { tick, bytes, .. } => Some((*tick, bytes)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_slowly_changing_blob_arrives_intact_under_loss_and_reorder_in_a_small_fraction_of_the_bytes() {
    let mut r = rig(Impairment {
        loss_permille: 100,
        duplicate_permille: 20,
        reorder_permille: 100,
        seed: 11,
    });
    for _ in 0..30 {
        r.step();
    }
    for tick in 0..300u32 {
        r.host.send_snapshot(1, tick, 0, &blob(tick));
        r.step();
    }
    for _ in 0..30 {
        r.step();
    }
    let got = snapshots(&r.client_events);
    println!("{:?}\n{:?}", r.host.stats(), r.client.stats());
    assert!(got.len() > 150, "only {} snapshots arrived", got.len());
    for (tick, bytes) in &got {
        assert_eq!(**bytes, blob(*tick), "tick {tick} is wrong");
    }
    let s = r.host.stats();
    assert!(s.delta_snapshots > 150, "{s:?}");
    let ratio = s.snapshot_payload_bytes as f64 / s.snapshot_raw_bytes as f64;
    println!(
        "delta ratio {ratio:.4} (full {} delta {})",
        s.full_snapshots, s.delta_snapshots
    );
    assert!(ratio < 0.12, "{ratio}");
    let c = r.client.stats();
    assert!(c.delta_snapshots > 100 && c.full_snapshots >= 1);
    assert!(c.interpolation_delay_us >= 20_000);
}

#[test]
fn the_host_knows_which_snapshots_the_client_confirmed() {
    let mut r = rig(Impairment {
        loss_permille: 300,
        duplicate_permille: 0,
        reorder_permille: 0,
        seed: 5,
    });
    for _ in 0..30 {
        r.step();
    }
    assert_eq!(r.host.acked_snapshot_tick(1), None);
    assert!(r.host.acked_snapshot_ticks(1).is_empty());
    for tick in 0..120u32 {
        r.host.send_snapshot(1, tick, 0, &blob(tick));
        r.step();
    }
    for _ in 0..30 {
        r.step();
    }
    let acked = r.host.acked_snapshot_ticks(1);
    let newest = r.host.acked_snapshot_tick(1).expect("some were confirmed");
    assert_eq!(acked.last().copied(), Some(newest));
    assert!(
        acked.windows(2).all(|w| w[0] < w[1]),
        "oldest first: {acked:?}"
    );
    assert!(acked.len() >= 20, "{acked:?}");
    // Under 30 % loss some snapshots in between were never confirmed.
    assert!(
        acked.len() < (newest - acked[0] + 1) as usize,
        "the lost ones are missing: {acked:?}"
    );
    assert_eq!(r.host.acked_snapshot_tick(9), None, "an unknown seat");
}

#[test]
fn a_lost_baseline_recovers_with_a_full_snapshot() {
    let blackout = Rc::new(Cell::new(false));
    let net = LoopbackNet::new();
    let (ht, ct) = (net.node(), net.node());
    let server = ht.peer_id();
    let mut r = Rig {
        host: HostEndpoint::new(ht, HostConfig::new(hs())),
        client: ClientEndpoint::connect(
            Gate {
                inner: ct,
                blackout: blackout.clone(),
            },
            server,
            ClientConfig::new(hs(), "Sam"),
            0,
        ),
        now: 0,
        host_events: Vec::new(),
        client_events: Vec::new(),
    };
    for _ in 0..10 {
        r.step();
    }
    let mut tick = 0u32;
    for _ in 0..40 {
        r.host.send_snapshot(1, tick, 0, &blob(tick));
        r.step();
        tick += 1;
    }
    assert!(r.client.last_baseline_tick() != u32::MAX, "deltas flow");
    // The client's acknowledgements stop for a long while: the host runs out of baselines.
    blackout.set(true);
    for _ in 0..200 {
        r.host.send_snapshot(1, tick, 0, &blob(tick));
        r.step();
        tick += 1;
    }
    blackout.set(false);
    r.client_events.clear();
    for _ in 0..120 {
        r.host.send_snapshot(1, tick, 0, &blob(tick));
        r.step();
        tick += 1;
    }
    let got = snapshots(&r.client_events);
    assert!(!got.is_empty(), "the stream recovered");
    for (t, bytes) in &got {
        assert_eq!(**bytes, blob(*t));
    }
    assert!(got.len() > 60, "{}", got.len());
}

#[test]
fn a_client_back_within_the_hold_gets_its_seat_and_one_back_later_a_new_one() {
    for (away_us, same_seat) in [(30_000_000u64, true), (95_000_000, false)] {
        let blackout = Rc::new(Cell::new(false));
        let net = LoopbackNet::new();
        let (ht, ct) = (net.node(), net.node());
        let server = ht.peer_id();
        let mut r = Rig {
            host: HostEndpoint::new(ht, HostConfig::new(hs())),
            client: ClientEndpoint::connect(
                Gate {
                    inner: ct,
                    blackout: blackout.clone(),
                },
                server,
                ClientConfig::new(hs(), "Sam"),
                0,
            ),
            now: 0,
            host_events: Vec::new(),
            client_events: Vec::new(),
        };
        for _ in 0..30 {
            r.step();
        }
        assert!(r.client.is_connected());
        r.host_events.clear();
        // Nothing the client sends gets through for a while; both sides go on polling.
        blackout.set(true);
        let until = r.now + away_us;
        while r.now < until {
            r.now += 250_000;
            r.host_events.extend(r.host.poll(r.now));
            r.client_events.extend(r.client.poll(r.now));
        }
        if same_seat {
            assert!(
                !r.host_events
                    .iter()
                    .any(|e| matches!(e, HostEvent::Left { .. })),
                "{:?}",
                r.host_events
            );
        } else {
            assert!(r.host_events.contains(&HostEvent::Left { slot: 1 }));
        }
        assert!(r.client_events.contains(&ClientEvent::Reconnecting));
        r.client_events.clear();
        r.host_events.clear();
        blackout.set(false);
        for _ in 0..1500 {
            r.step();
            if r.client.is_connected() {
                break;
            }
        }
        for _ in 0..30 {
            r.step();
        }
        assert!(r.client.is_connected(), "{:?}", r.client_events);
        assert!(
            r.client_events
                .contains(&ClientEvent::Connected { slot: 1 })
        );
        if same_seat {
            assert!(
                r.host_events.contains(&HostEvent::Rejoined { slot: 1 }),
                "{:?}",
                r.host_events
            );
        } else {
            assert!(
                r.host_events.contains(&HostEvent::Joined {
                    slot: 1,
                    name: "Sam".to_owned()
                }),
                "{:?}",
                r.host_events
            );
        }
        // And the stream works again, from a full snapshot.
        r.client_events.clear();
        for t in 0..30u32 {
            r.host.send_snapshot(1, 5000 + t, 0, &blob(t));
            r.step();
        }
        let got = snapshots(&r.client_events);
        assert!(got.len() > 20, "{}", got.len());
        assert_eq!(got[0].1, &blob(got[0].0 - 5000));
    }
}

#[test]
fn a_held_seat_is_not_given_to_somebody_else() {
    let net = LoopbackNet::new();
    let (ht, c1, c2) = (net.node(), net.node(), net.node());
    let server = ht.peer_id();
    let mut hc = HostConfig::new(hs());
    hc.max_players = 2; // the host and one client
    let mut host = HostEndpoint::new(ht, hc);
    let mut a = ClientEndpoint::connect(c1, server, ClientConfig::new(hs(), "Sam"), 0);
    let mut now = 0;
    for _ in 0..10 {
        now += STEP;
        host.poll(now);
        a.poll(now);
    }
    assert!(a.is_connected());
    // Sam goes dark; the host times him out and holds the seat.
    while now < 15_000_000 {
        now += 500_000;
        host.poll(now);
    }
    let mut b = ClientEndpoint::connect(c2, server, ClientConfig::new(hs(), "Max"), now);
    let mut refused = false;
    for _ in 0..30 {
        now += STEP;
        host.poll(now);
        refused |= b
            .poll(now)
            .iter()
            .any(|e| matches!(e, ClientEvent::Refused { .. }));
    }
    assert!(refused && !b.is_connected());
    assert_eq!(host.stats().held_seats, 1);
}

#[test]
fn the_impaired_link_delays_a_whole_session() {
    let net = LoopbackNet::new();
    let (ht, ct) = (net.node(), net.node());
    let server = ht.peer_id();
    let link = LinkConfig {
        latency_us: 50_000,
        ..LinkConfig::default()
    };
    let mut r = Rig {
        host: HostEndpoint::new(ht, HostConfig::new(hs())),
        client: ClientEndpoint::connect(
            Impaired::new(ct, link, 3),
            server,
            ClientConfig::new(hs(), "Sam"),
            0,
        ),
        now: 0,
        host_events: Vec::new(),
        client_events: Vec::new(),
    };
    for _ in 0..120 {
        r.step();
    }
    assert!(r.client.is_connected());
    // Pings cross the delayed link both ways: about 100 ms round trip.
    let rtt = r.client.rtt_us().expect("measured");
    assert!((90_000..=140_000).contains(&rtt), "{rtt}");
}

/// What the host's scoreboard shows for the client in seat 1 (T08-069), after `per_step` snapshots per step.
fn measured_loss(imp: Impairment, per_step: u32) -> Option<u32> {
    let mut r = rig(imp);
    for _ in 0..30 {
        r.step();
    }
    let mut tick = 0u32;
    for _ in 0..900 {
        for _ in 0..per_step {
            // 300 bytes: one datagram, so a lost datagram is a lost snapshot.
            r.host.send_snapshot(1, tick, 0, &blob(tick)[..300]);
            tick += 1;
        }
        r.step();
    }
    for _ in 0..90 {
        r.step();
    }
    // Let the last ones pass their grace time.
    r.host.send_snapshot(1, tick, 0, &blob(tick)[..300]);
    r.step();
    r.host.link_quality(1).expect("seated").loss_permille()
}

#[test]
fn a_link_without_impairment_reports_no_loss_however_rarely_the_client_confirms() {
    // The client confirms only its newest snapshot per flush; three arrive between two flushes.
    for per_step in [1, 3] {
        let loss = measured_loss(Impairment::default(), per_step);
        assert_eq!(loss, Some(0), "{per_step} per step");
    }
}

#[test]
fn five_percent_loss_is_reported_as_about_five_percent() {
    let loss = measured_loss(
        Impairment {
            loss_permille: 50,
            seed: 5,
            ..Impairment::default()
        },
        1,
    )
    .expect("enough snapshots to say");
    assert!((20..=90).contains(&loss), "{loss} permille");
}

/// A busy fight over a link of 100 ms and 2 % loss: every event arrives, in order, and soon.
#[test]
fn a_busy_fights_events_all_arrive_and_soon() {
    const TICKS: u32 = 120;
    const EACH: u32 = 12;
    let link = LinkConfig {
        latency_us: 50_000,
        loss_ppm: 20_000,
        ..LinkConfig::default()
    };
    let net = LoopbackNet::new();
    let (ht, ct) = (net.node(), net.node());
    let server = ht.peer_id();
    let mut host = HostEndpoint::new(Impaired::new(ht, link, 5), HostConfig::new(hs()));
    let mut client = ClientEndpoint::connect(ct, server, ClientConfig::new(hs(), "Sam"), 0);
    let mut now = 0;
    let mut late = Vec::new();
    let mut seen = Vec::new();
    for step in 0..TICKS + 400 {
        now += STEP;
        host.set_tick(step);
        let _ = host.poll(now);
        for e in client.poll(now) {
            if let ClientEvent::Event { bytes, .. } = e {
                let n = u32::from_le_bytes(bytes[..4].try_into().unwrap());
                late.push(step - (60 + n / EACH));
                seen.push(n);
            }
        }
        if (60..60 + TICKS).contains(&step) {
            for i in 0..EACH {
                let mut bytes = vec![0; 28];
                bytes[..4].copy_from_slice(&((step - 60) * EACH + i).to_le_bytes());
                host.send_event(&bytes);
            }
        }
        host.flush(now);
        client.flush(now);
    }
    late.sort_unstable();
    println!(
        "{} of {} came, the median {} ticks late, the last {}",
        seen.len(),
        TICKS * EACH,
        late[late.len() / 2],
        late[late.len() - 1]
    );
    assert!(seen.iter().copied().eq(0..TICKS * EACH), "all, in order");
    assert!(late[late.len() / 2] <= 6, "soon");
    assert!(late[late.len() - 1] <= 30, "and never long after");
}

/// T08-135: a player whose link is gone is sent about as much as one who answers, not nine times that (as it was): what is sent
/// into the hole comes out of it at once when the link is back, and until then it takes the room of the others' news.
#[test]
fn a_silent_client_is_not_sent_many_times_what_a_talking_one_is() {
    let blackout = Rc::new(Cell::new(false));
    let net = LoopbackNet::new();
    let (ht, ct) = (net.node(), net.node());
    let server = ht.peer_id();
    let mut r = Rig {
        host: HostEndpoint::new(ht, HostConfig::new(hs())),
        client: ClientEndpoint::connect(
            Gate {
                inner: ct,
                blackout: blackout.clone(),
            },
            server,
            ClientConfig::new(hs(), "Sam"),
            0,
        ),
        now: 0,
        host_events: Vec::new(),
        client_events: Vec::new(),
    };
    for _ in 0..10 {
        r.step();
    }
    // A fight of seven: about as many events, and a snapshot of about the size, as was seen in one.
    let mut tick = 0u32;
    let mut second = |r: &mut Rig<_, _>| {
        let before = r.host.stats().bytes_out_total;
        for _ in 0..60 {
            r.host.send_event(&[7; 40]);
            if tick.is_multiple_of(2) {
                r.host.send_snapshot(1, tick, 0, &blob(tick)[..5_000]);
            }
            r.step();
            tick += 1;
        }
        r.host.stats().bytes_out_total - before
    };
    second(&mut r);
    let talking = second(&mut r);
    blackout.set(true);
    let silent: Vec<u64> = (0..9).map(|_| second(&mut r)).collect();
    println!("talking {talking}, silent {silent:?} bytes a second");
    assert!(
        silent[1..].iter().all(|s| *s <= talking * 5 / 4),
        "{silent:?}"
    );
    // The link is back: everything goes on, and no event is missing.
    blackout.set(false);
    second(&mut r);
    // The last event is still on its way.
    r.step();
    let events = r.client_events.iter();
    let events = events.filter(|e| matches!(e, ClientEvent::Event { .. }));
    assert_eq!(events.count(), 12 * 60);
}

/// What became of the events of a fight: the bytes the host sent for them, and how late they came (in rounds): the median, the
/// 99th of a hundred and the last.
fn events_of_a_fight(link: LinkConfig, each: u32, seed: u64) -> (u64, [u32; 3]) {
    const TICKS: u32 = 600;
    let net = LoopbackNet::new();
    let (ht, ct) = (net.node(), net.node());
    let server = ht.peer_id();
    let mut host = HostEndpoint::new(Impaired::new(ht, link, seed), HostConfig::new(hs()));
    let mut client = ClientEndpoint::connect(ct, server, ClientConfig::new(hs(), "Sam"), 0);
    let (mut now, mut before) = (0, 0);
    let (mut late, mut seen) = (Vec::new(), Vec::new());
    for step in 0..TICKS + 500 {
        now += STEP;
        host.set_tick(step);
        let _ = host.poll(now);
        for e in client.poll(now) {
            if let ClientEvent::Event { bytes, .. } = e {
                let n = u32::from_le_bytes(bytes[..4].try_into().unwrap());
                if n == u32::MAX {
                    continue;
                }
                late.push(step - (120 + n / each));
                seen.push(n);
            }
        }
        if step == 60 {
            // The host sends one event alone until it is confirmed: that is over before the fight.
            host.send_event(&u32::MAX.to_le_bytes());
        }
        if step == 120 {
            before = host.stats().bytes_out_total;
        }
        // Small snapshots, by which the host knows the line.
        if step % 2 == 0 {
            host.send_snapshot(1, step, 0, &step.to_le_bytes());
        }
        if (120..120 + TICKS).contains(&step) {
            for i in 0..each {
                let mut bytes = vec![0; 60];
                bytes[..4].copy_from_slice(&((step - 120) * each + i).to_le_bytes());
                host.send_event(&bytes);
            }
        }
        host.flush(now);
        client.flush(now);
    }
    assert!(seen.iter().copied().eq(0..TICKS * each), "all, in order");
    late.sort_unstable();
    let at = |permille: usize| late[(late.len() - 1) * permille / 1000];
    let sent = host.stats().bytes_out_total - before;
    (sent, [at(500), at(990), at(1000)])
}

/// T08-141: an event is not repeated in every round until its confirmation has come all the way back (a player 180 ms away
/// was sent each one six times), and one that is lost is not missed for long, however many are on their way (it was sent again
/// only once it was one of the sixteen oldest, more than a second later).
#[test]
fn a_far_players_events_cost_what_a_near_ones_do_and_a_lost_one_comes_soon() {
    let line = |latency_ms: u64, loss_percent: u32| LinkConfig {
        latency_us: latency_ms * 1000,
        loss_ppm: loss_percent * 10_000,
        ..LinkConfig::default()
    };
    let (near, _) = events_of_a_fight(line(0, 0), 1, 5);
    let (far, late) = events_of_a_fight(line(90, 0), 1, 5);
    println!("near {near} bytes, far {far}, late {late:?}");
    assert!(far <= near * 5 / 4, "{far} bytes, near {near}");
    assert!(late[2] <= 7, "{late:?}");
    // Which ones are lost is luck (of 300 lines a quarter lose the same event twice): the middle one of many counts.
    let mut bad: Vec<_> = (1..=41)
        .map(|seed| events_of_a_fight(line(90, 8), 1, seed))
        .collect();
    let most = bad.iter().map(|(bytes, _)| *bytes).max().unwrap();
    assert!(most <= near * 2, "{most} bytes on a bad line, near {near}");
    bad.sort_by_key(|(_, late)| late[1]);
    println!("far and bad, late {:?}", bad[20].1);
    assert!(bad[20].1[1] <= 10, "{:?}", bad[20].1);
    let (_, late) = events_of_a_fight(line(90, 8), 4, 5);
    println!("a busy fight, late {late:?}");
    assert!(late[1] <= 10 && late[2] <= 30, "{late:?}");
}

/// A world of about 8 kB of numbers that look alike nowhere, in which now and then somebody appears: his record moves all that
/// comes after it.
fn world(n: u32) -> Vec<u8> {
    let mut b: Vec<u8> = (0..8_000u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    for k in 0..n / 15 {
        let at = 1_000 + (k as usize * 64) % 2_000;
        b.splice(at..at, [k as u8 | 1; 64]);
    }
    for k in 0..40 {
        b[k * 5] = b[k * 5].wrapping_add(n as u8);
    }
    b
}

/// The snapshots of ten seconds over `link`: the bytes a second, how many arrived of how many, and the longest gap between two
/// that arrived (in snapshots).
fn snapshots_over(link: LinkConfig, older: bool) -> (u64, usize, u32, u32) {
    const N: u32 = 300;
    let net = LoopbackNet::new();
    let (ht, ct) = (net.node(), net.node());
    let server = ht.peer_id();
    let mut host = HostEndpoint::new(Impaired::new(ht, link, 5), HostConfig::new(hs()));
    let ct = Older(ct, older);
    let mut client = ClientEndpoint::connect(ct, server, ClientConfig::new(hs(), "Sam"), 0);
    let mut now = 0;
    let mut before = 0;
    let mut got = Vec::new();
    for step in 0..2 * N + 200 {
        now += STEP;
        host.set_tick(step);
        let _ = host.poll(now);
        for (tick, bytes) in snapshots(&client.poll(now)) {
            assert_eq!(*bytes, world(tick / 2), "tick {tick} is wrong");
            got.push(tick / 2);
        }
        if step == 160 {
            before = host.stats().bytes_out_total;
        }
        if step % 2 == 0 && step < 2 * N + 160 {
            host.send_snapshot(1, step, 0, &world(step / 2));
        }
        host.flush(now);
        client.flush(now);
    }
    got.retain(|n| *n >= 80);
    let gap = got.windows(2).map(|w| w[1] - w[0]).max().unwrap_or(0);
    let sent = (host.stats().bytes_out_total - before) / 10;
    (sent, got.len(), N, gap)
}

/// T08-141: who appears in a fight moves all that comes after him in the bytes, and a player 180 ms away was sent the whole
/// moved world until his confirmation was back: six times. On a line that loses packets nothing hangs on one that may be lost.
#[test]
fn a_far_players_snapshots_do_not_repeat_a_shifted_world() {
    let line = |latency_us: u64, loss_ppm: u32| LinkConfig {
        latency_us,
        loss_ppm,
        ..LinkConfig::default()
    };
    let (near, ..) = snapshots_over(line(0, 0), true);
    let (far, got, of, gap) = snapshots_over(line(90_000, 0), true);
    println!("near {near} bytes a second, far {far}");
    assert!(far <= near * 3, "{far} bytes a second, near {near}");
    assert_eq!((got, gap), (of as usize, 1), "and all of them arrive");
    let (sent, got, _, gap) = snapshots_over(line(90_000, 80_000), true);
    println!("over a bad line {sent}: {got} arrive, {gap} apart at most");
    assert!(got >= 180 && gap <= 7, "{got} arrive, {gap} apart at most");
}

/// T08-168: with a guest whose game knows it, who appears costs his own record wherever he stands in the bytes. Each snapshot
/// fits a datagram then, and a bad line loses only the snapshots whose one datagram it loses.
#[test]
fn who_appears_costs_his_own_record_and_not_the_world_after_it() {
    for (latency_us, loss_ppm) in [(0, 0), (90_000, 0), (90_000, 80_000)] {
        let link = || LinkConfig {
            latency_us,
            loss_ppm,
            ..LinkConfig::default()
        };
        let (older, older_got, of, older_gap) = snapshots_over(link(), true);
        let (sent, got, _, gap) = snapshots_over(link(), false);
        let said = format!(
            "{} ms, {} % lost: {older} bytes a second and {older_got} of {of} arrive, {older_gap} apart at most; now {sent}, {got}, {gap}",
            latency_us / 1000,
            loss_ppm / 10_000
        );
        println!("{said}");
        assert!(sent * 2 < older, "{said}");
        assert!(got >= older_got && gap <= older_gap.max(4), "{said}");
        assert!(got * 100 >= of as usize * 88, "{said}");
    }
}

/// T08-171: each side knows the other's newest word soon, over a bad line too.
#[test]
fn a_word_gets_across_a_bad_line() {
    let mut rig = rig(Impairment {
        loss_permille: 200,
        seed: 5,
        ..Impairment::default()
    });
    for _ in 0..200 {
        rig.step();
    }
    assert!(rig.client.is_connected());
    assert_eq!(rig.client.host_word(), Some(0), "he knows words");
    for word in [7, 0x0102_0304, 0] {
        rig.client.set_word(word);
        rig.host.set_word(word + 1);
        // Lost at worst four times in a row.
        for _ in 0..36 {
            rig.step();
        }
        assert_eq!(rig.client.host_word(), Some(word + 1));
        assert_eq!(rig.host.words().collect::<Vec<_>>(), [(1, Some(word))]);
    }
}
