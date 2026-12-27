//! The snapshot stream over a bad link: deltas, lost baselines, reconnecting to the same seat.

use std::cell::Cell;
use std::rc::Rc;

use ss2_net::netsim::LinkConfig;
use ss2_net::protocol::{Handshake, ProtocolVersion};
use ss2_net::session::PeerId;
use ss2_transport::{
    ClientConfig, ClientEndpoint, ClientEvent, HostConfig, HostEndpoint, HostEvent, Impaired,
    Impairment, LoopbackNet, LoopbackTransport, Transport, TransportError,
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
            if let ClientEvent::Event { bytes } = e {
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
