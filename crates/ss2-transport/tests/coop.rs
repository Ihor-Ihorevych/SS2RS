//! The co-op endpoints over the loopback and over a real socket.

use ss2_net::protocol::{Handshake, ProtocolVersion};
use ss2_transport::{
    ClientConfig, ClientEndpoint, ClientEvent, HostConfig, HostEndpoint, HostEvent, Impairment,
    LoopbackNet, LoopbackTransport, Transport, UdpTransport,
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
    now: u64,
    host_events: Vec<HostEvent>,
    client_events: Vec<ClientEvent>,
}

fn rig(imp: Impairment, password: Option<&[u8]>, client_password: &[u8]) -> Rig {
    let net = LoopbackNet::with_impairment(imp);
    let (ht, ct) = (net.node(), net.node());
    let server = ht.peer_id();
    let mut hc = HostConfig::new(hs());
    hc.password = password.map(<[u8]>::to_vec);
    let mut cc = ClientConfig::new(hs(), "Sam");
    cc.password = client_password.to_vec();
    Rig {
        host: HostEndpoint::new(ht, hc),
        client: ClientEndpoint::connect(ct, server, cc, 0),
        now: 0,
        host_events: Vec::new(),
        client_events: Vec::new(),
    }
}

impl Rig {
    fn step(&mut self) {
        self.now += STEP;
        self.host_events.extend(self.host.poll(self.now));
        self.client_events.extend(self.client.poll(self.now));
        self.host.flush(self.now);
        self.client.flush(self.now);
    }
}

#[test]
fn join_inputs_snapshots_and_events() {
    let mut r = rig(Impairment::default(), None, b"");
    for _ in 0..5 {
        r.step();
    }
    assert!(r.host_events.contains(&HostEvent::Joined {
        slot: 1,
        name: "Sam".into()
    }));
    assert!(
        r.client_events
            .contains(&ClientEvent::Connected { slot: 1 })
    );

    let blob: Vec<u8> = (0..3500u32).map(|i| (i % 251) as u8).collect();
    r.host.send_event(b"door");
    r.host.send_event(b"boom");
    // A newcomer gets no snapshot before it has confirmed the first event (T08-130).
    r.step();
    r.step();
    for tick in 10..20u32 {
        // the client runs ahead of the host, as it does in play
        r.client.send_input(tick + 2, &[(tick + 2) as u8, 1]);
        r.step();
        r.host.set_tick(tick + 1);
        r.host_events.extend(r.host.poll(r.now));
        let ack = r.host.input_ack(1).unwrap_or(0);
        r.host.send_snapshot(1, tick, ack, &blob);
        r.step();
    }
    r.step();
    r.host.set_tick(100);
    r.host_events.extend(r.host.poll(r.now));
    let inputs: Vec<u32> = r
        .host_events
        .iter()
        .filter_map(|e| match e {
            HostEvent::Input {
                slot: 1,
                tick,
                bytes,
            } => {
                assert_eq!(bytes[0], *tick as u8);
                Some(*tick)
            }
            _ => None,
        })
        .collect();
    assert_eq!(inputs, (12..22).collect::<Vec<_>>());
    let snaps = r
        .client_events
        .iter()
        .filter(|e| matches!(e, ClientEvent::Snapshot { bytes, .. } if *bytes == blob))
        .count();
    assert_eq!(snaps, 10);
    let events: Vec<_> = r
        .client_events
        .iter()
        .filter_map(|e| match e {
            ClientEvent::Event { bytes, .. } => Some(bytes.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(events, vec![b"door".to_vec(), b"boom".to_vec()]);
    assert!(r.client.rtt_us().is_some());
    assert!(r.client.server_time_us(r.now).is_some());
}

#[test]
fn lossy_link_still_delivers_events_once_in_order_and_inputs_by_redundancy() {
    let mut r = rig(
        Impairment {
            loss_permille: 250,
            duplicate_permille: 100,
            reorder_permille: 200,
            seed: 42,
        },
        None,
        b"",
    );
    for _ in 0..200 {
        r.step();
        if r.client.is_connected() {
            break;
        }
    }
    assert!(r.client.is_connected());
    for i in 0..20u8 {
        r.host.send_event(&[i]);
    }
    let first = 100u32;
    for tick in first..first + 200 {
        r.client.send_input(tick + 3, &[tick as u8]);
        r.step();
        r.host.set_tick(tick + 1);
        r.host_events.extend(r.host.poll(r.now));
    }
    for _ in 0..100 {
        r.step();
    }
    r.host.set_tick(1000);
    r.host_events.extend(r.host.poll(r.now));
    let events: Vec<u8> = r
        .client_events
        .iter()
        .filter_map(|e| match e {
            ClientEvent::Event { bytes, .. } => Some(bytes[0]),
            _ => None,
        })
        .collect();
    assert_eq!(events, (0..20).collect::<Vec<_>>());
    let got = r
        .host_events
        .iter()
        .filter(|e| matches!(e, HostEvent::Input { .. }))
        .count();
    // With 25% loss and three-fold redundancy nearly every input gets through.
    assert!(got >= 180, "only {got} of 200 inputs arrived");
    assert!(
        !r.host_events
            .iter()
            .any(|e| matches!(e, HostEvent::Left { .. }))
    );
}

#[test]
fn a_fragmented_snapshot_is_reassembled_and_an_older_one_is_ignored() {
    let mut r = rig(Impairment::default(), None, b"");
    for _ in 0..5 {
        r.step();
    }
    let blob = vec![1u8; 2500];
    r.host.send_snapshot(1, 6, 0, &blob);
    r.step();
    let n = r
        .client_events
        .iter()
        .filter(|e| matches!(e, ClientEvent::Snapshot { tick: 6, .. }))
        .count();
    assert_eq!(n, 1);
    // An older snapshot arriving later is ignored.
    r.host.send_snapshot(1, 5, 0, &blob);
    r.step();
    assert!(
        !r.client_events
            .iter()
            .any(|e| matches!(e, ClientEvent::Snapshot { tick: 5, .. }))
    );
}

#[test]
fn a_wrong_password_is_refused() {
    let mut r = rig(Impairment::default(), Some(b"secret"), b"nope");
    for _ in 0..5 {
        r.step();
    }
    assert!(
        r.client_events
            .iter()
            .any(|e| matches!(e, ClientEvent::Refused { .. }))
    );
    assert!(!r.client.is_connected());
    assert!(r.host_events.is_empty());

    let mut ok = rig(Impairment::default(), Some(b"secret"), b"secret");
    for _ in 0..5 {
        ok.step();
    }
    assert!(ok.client.is_connected());
}

#[test]
fn a_silent_client_times_out_and_kick_reports_left() {
    let mut r = rig(Impairment::default(), None, b"");
    for _ in 0..5 {
        r.step();
    }
    assert_eq!(r.host.client_count(), 1);
    // The client stops polling and flushing: it goes silent.
    for _ in 0..4500 {
        r.now += STEP;
        r.host_events.extend(r.host.poll(r.now));
    }
    assert!(r.host_events.contains(&HostEvent::Left { slot: 1 }));
    assert_eq!(r.host.client_count(), 0);

    let mut k = rig(Impairment::default(), None, b"");
    for _ in 0..5 {
        k.step();
    }
    k.host.kick(1, "bye");
    k.step();
    assert!(k.host_events.contains(&HostEvent::Left { slot: 1 }));
    assert!(
        k.client_events
            .iter()
            .any(|e| matches!(e, ClientEvent::Disconnected { reason } if reason.contains("bye")))
    );
}

/// A client's socket that, once the flag is set, loses what has arrived by the next look.
struct LoseNext(UdpTransport, std::rc::Rc<std::cell::Cell<bool>>);

impl Transport for LoseNext {
    fn send(
        &mut self,
        to: ss2_net::session::PeerId,
        bytes: &[u8],
    ) -> Result<(), ss2_transport::TransportError> {
        self.0.send(to, bytes)
    }
    fn recv(&mut self) -> Option<(ss2_net::session::PeerId, Vec<u8>)> {
        if self.1.take() {
            while self.0.recv().is_some() {}
        }
        self.0.recv()
    }
    fn forget(&mut self, peer: ss2_net::session::PeerId) {
        self.0.forget(peer);
    }
}

/// T10-018b: over a real socket, whose datagram with the goodbye is lost: the client plays on, is told again, and does
/// not take its seat back by itself. A new connection may join.
#[test]
fn a_kick_whose_goodbye_is_lost_still_throws_the_client_out() {
    let ht = UdpTransport::bind("127.0.0.1:0").unwrap();
    let addr = ht.local_addr().unwrap();
    let mut host = HostEndpoint::new(ht, HostConfig::new(hs()));
    let lose = std::rc::Rc::new(std::cell::Cell::new(false));
    let join = |now| {
        let mut ct = UdpTransport::bind_for(addr).unwrap();
        let server = ct.connect_to(addr);
        let mut cc = ClientConfig::new(hs(), "Net");
        cc.reconnect = Some(ss2_net::reconnect::BackoffPolicy::default());
        ClientEndpoint::connect(LoseNext(ct, lose.clone()), server, cc, now)
    };
    let mut now = 0u64;
    let mut client = join(now);
    let run = |now: &mut u64,
               host: &mut HostEndpoint<UdpTransport>,
               client: &mut ClientEndpoint<LoseNext>,
               steps: u32| {
        let (mut told, mut left) = (Vec::new(), 0);
        for _ in 0..steps {
            *now += STEP;
            host.poll(*now);
            told.extend(client.poll(*now));
            client.send_input((*now / STEP) as u32, &[1]);
            host.flush(*now);
            client.flush(*now);
            std::thread::sleep(std::time::Duration::from_millis(1));
            left = host.client_count();
        }
        (told, left)
    };
    assert_eq!(run(&mut now, &mut host, &mut client, 60).1, 1);
    host.kick(1, "bye");
    // What is on its way to the client now, the goodbye with it, is lost.
    std::thread::sleep(std::time::Duration::from_millis(20));
    lose.set(true);
    let (told, left) = run(&mut now, &mut host, &mut client, 120);
    assert!(
        told.iter()
            .any(|e| matches!(e, ClientEvent::Disconnected { reason } if reason.contains("bye"))),
        "{told:?}"
    );
    assert!(!told.contains(&ClientEvent::Reconnecting));
    assert_eq!(left, 0);
    let mut again = join(now);
    assert_eq!(
        run(&mut now, &mut host, &mut again, 60).1,
        1,
        "a new connection joins"
    );
}

/// T08-184: wrong passwords are counted by the address: a new port for each did not stop anybody. A minute later the right one is
/// let in.
#[test]
fn a_new_port_does_not_give_new_tries_at_the_password() {
    let ht = UdpTransport::bind("127.0.0.1:0").unwrap();
    let addr = ht.local_addr().unwrap();
    let mut hc = HostConfig::new(hs());
    hc.password = Some(b"secret".to_vec());
    let mut host = HostEndpoint::new(ht, hc);
    // What a new client with this password is told.
    let mut try_it = |password: &[u8], mut now: u64| {
        let mut ct = UdpTransport::bind_for(addr).unwrap();
        let server = ct.connect_to(addr);
        let mut cc = ClientConfig::new(hs(), "Net");
        cc.password = password.to_vec();
        let mut client = ClientEndpoint::connect(ct, server, cc, now);
        for _ in 0..400 {
            now += 1_000;
            client.flush(now);
            std::thread::sleep(std::time::Duration::from_millis(1));
            host.poll(now);
            host.flush(now);
            for e in client.poll(now) {
                match e {
                    ClientEvent::Connected { .. } => return ("in".to_owned(), 0),
                    ClientEvent::Refused { reason } => {
                        return (reason, host.take_wrong_passwords());
                    }
                    _ => {}
                }
            }
        }
        panic!("no answer");
    };
    for n in 0..10 {
        let (told, wrong) = try_it(b"guess", n * 1_000_000);
        assert!(told.contains("password") && wrong >= 1, "{n}: {told}");
    }
    let (told, wrong) = try_it(b"secret", 20_000_000);
    assert!(told.starts_with("too many") && wrong == 0, "{told}");
    assert_eq!(try_it(b"secret", 61_000_000).0, "in");
}

#[test]
fn real_sockets_on_localhost() {
    let ht = UdpTransport::bind("127.0.0.1:0").unwrap();
    let addr = ht.local_addr().unwrap();
    let mut host = HostEndpoint::new(ht, HostConfig::new(hs()));
    let mut ct = UdpTransport::bind_for(addr).unwrap();
    let server = ct.connect_to(addr);
    let mut client = ClientEndpoint::connect(ct, server, ClientConfig::new(hs(), "Net"), 0);
    let mut now = 0u64;
    let (mut joined, mut connected, mut snap) = (false, false, false);
    for _ in 0..400 {
        now += 5_000;
        std::thread::sleep(std::time::Duration::from_millis(2));
        for e in host.poll(now) {
            if matches!(e, HostEvent::Joined { slot: 1, .. }) {
                joined = true;
                host.send_snapshot(1, 1, 0, &vec![3u8; 2600]);
            }
        }
        for e in client.poll(now) {
            match e {
                ClientEvent::Connected { slot: 1 } => connected = true,
                ClientEvent::Snapshot { bytes, .. } => snap = bytes.len() == 2600,
                _ => {}
            }
        }
        if joined && connected && snap {
            break;
        }
    }
    assert!(joined && connected && snap, "{joined} {connected} {snap}");
}

#[test]
fn oversize_datagrams_are_refused_by_every_transport() {
    let mut t = UdpTransport::bind("127.0.0.1:0").unwrap();
    let p = t.connect_to("127.0.0.1:9".parse().unwrap());
    assert!(t.send(p, &vec![0; 2000]).is_err());
}

#[test]
fn a_ready_stamp_reaches_the_host_until_it_is_cleared() {
    let mut r = rig(Impairment::default(), None, b"");
    for _ in 0..5 {
        r.step();
    }
    r.client.set_ready(Some(9));
    for _ in 0..3 {
        r.step();
    }
    let ready = |r: &Rig| {
        r.host_events
            .iter()
            .filter(|e| matches!(e, HostEvent::Ready { slot: 1, stamp: 9 }))
            .count()
    };
    assert!(ready(&r) >= 2, "repeated with every flush: {}", ready(&r));
    r.client.set_ready(None);
    r.step();
    let seen = ready(&r);
    for _ in 0..5 {
        r.step();
    }
    assert_eq!(ready(&r), seen, "nothing more once it is cleared");
}

#[test]
fn a_big_whole_snapshot_goes_out_at_a_pace_and_arrives_whole() {
    let mut r = rig(Impairment::default(), None, b"");
    for _ in 0..5 {
        r.step();
    }
    // 150 fragments of poorly compressible bytes.
    let blob: Vec<u8> = (0..150_000u32)
        .map(|i| i.wrapping_mul(2_654_435_761).to_le_bytes()[2])
        .collect();
    let before = r.host.stats().bytes_out_total;
    r.host.send_snapshot(1, 10, 0, &blob);
    let burst = r.host.stats().bytes_out_total - before;
    assert!(
        burst < 40_000,
        "only the first fragments go at once: {burst} B"
    );
    // Nothing newer is started while the rest is on its way.
    r.host.send_snapshot(1, 11, 0, &blob);
    assert_eq!(r.host.stats().bytes_out_total - before, burst);
    let mut steps = 0;
    while !r
        .client_events
        .iter()
        .any(|e| matches!(e, ClientEvent::Snapshot { tick: 10, .. }))
    {
        steps += 1;
        assert!(steps < 90, "the snapshot arrives");
        r.step();
    }
    assert!(steps >= 3, "it took a few flushes, not one: {steps}");
    assert!(
        r.client_events
            .iter()
            .any(|e| matches!(e, ClientEvent::Snapshot { tick: 10, bytes, .. } if *bytes == blob))
    );
}

/// T10-014b: what a client says arrives once and in order over a link that loses, repeats and reorders.
#[test]
fn what_is_said_arrives_once_and_in_order_over_a_bad_link() {
    let mut r = rig(
        Impairment {
            loss_permille: 300,
            duplicate_permille: 200,
            reorder_permille: 200,
            ..Impairment::default()
        },
        None,
        b"",
    );
    assert!(!r.client.say(b""), "nothing to say");
    assert!(!r.client.say(&[1; 801]), "too long");
    // Said before the link is up: it waits.
    let words: Vec<Vec<u8>> = (0..8u8).map(|i| vec![i; 5]).collect();
    for w in &words {
        assert!(r.client.say(w));
    }
    assert!(!r.client.say(b"one too many"));
    for _ in 0..900 {
        r.step();
    }
    let heard: Vec<Vec<u8>> = r
        .host_events
        .iter()
        .filter_map(|e| match e {
            HostEvent::Said { slot: 1, bytes } => Some(bytes.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(heard, words);
}

/// T03-108: a host that plays for an evening sees guests come and go a hundred times, some of them saying goodbye and some of them
/// going silent: nothing it keeps about them may outlive them (clients, held seats, strangers, the snapshots sent); its log of events
/// and its list of refused addresses stay within their own bounds.
#[test]
fn a_hundred_guests_come_and_go_and_the_host_keeps_nothing_of_them() {
    let net = LoopbackNet::with_impairment(Impairment::default());
    let ht = net.node();
    let server = ht.peer_id();
    let mut host = HostEndpoint::new(ht, HostConfig::new(hs()));
    let blob: Vec<u8> = (0..2000u32).map(|i| (i % 251) as u8).collect();
    let mut now = 0u64;
    let mut worst = 0usize;
    for round in 0..100u32 {
        let mut client = ClientEndpoint::connect(
            net.node(),
            server,
            ClientConfig::new(hs(), &format!("Guest{round}")),
            now,
        );
        for tick in 0..12u32 {
            now += STEP;
            host.poll(now);
            client.poll(now);
            host.set_tick(tick + 1);
            if tick > 4 {
                host.send_event(b"door");
                host.send_snapshot(1, tick, 0, &blob);
            }
            host.flush(now);
            client.flush(now);
        }
        assert_eq!(host.client_count(), 1, "round {round}: the guest is in");
        if round % 2 == 0 {
            client.disconnect();
            client.flush(now);
        }
        // An odd round's guest just stops: the host gives it up when it has been silent long enough.
        for _ in 0..4500 {
            now += STEP;
            host.poll(now);
            host.flush(now);
        }
        assert_eq!(host.client_count(), 0, "round {round}: the guest is gone");
        let held = host.sizes();
        worst = worst.max(
            held.iter()
                .filter(|(k, _)| *k != "refused")
                .map(|(_, n)| *n)
                .sum(),
        );
        for (name, n) in &held {
            match *name {
                // The log keeps its last events whoever is there.
                "event log" => assert!(*n <= 2_048, "round {round}: {held:?}"),
                // The addresses of those it did not keep, to a number (`MAX_REFUSED_TRACKED`).
                "refused" => assert!(*n <= 256, "round {round}: {held:?}"),
                _ => assert_eq!(*n, 0, "round {round}: {name} is not empty: {held:?}"),
            }
        }
    }
    assert!(worst <= 2_048, "the host's tables only grow: {worst}");
}

/// T08-147: an input whose packet comes after its tick was handed out is reported once as a late one, and the copies of
/// inputs that were handed out, which every packet carries, are not.
#[test]
fn an_input_that_comes_after_its_tick_is_reported_once_as_late() {
    let mut r = rig(Impairment::default(), None, b"");
    for _ in 0..10 {
        r.step();
    }
    assert!(r.client.is_connected());
    // Tick 100 comes in time.
    r.host.set_tick(100);
    r.client.send_input(100, &[100]);
    r.step();
    r.host_events.extend(r.host.poll(r.now));
    assert!(
        r.host_events
            .iter()
            .any(|e| matches!(e, HostEvent::Input { tick: 100, .. }))
    );
    // The host plays on to tick 110 before the client's next packets arrive.
    r.host.set_tick(111);
    r.host_events.extend(r.host.poll(r.now));
    r.host_events.clear();
    for tick in [101u32, 102] {
        r.client.send_input(tick, &[tick as u8]);
        r.step();
        r.host_events.extend(r.host.poll(r.now));
    }
    let late: Vec<(u32, Vec<u8>)> = r
        .host_events
        .iter()
        .filter_map(|e| match e {
            HostEvent::LateInput {
                slot: 1,
                tick,
                bytes,
            } => Some((*tick, bytes.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        late,
        [(101, vec![101]), (102, vec![102])],
        "each once, though the second packet carried the first again, and 100 was not late"
    );
    assert!(
        !r.host_events
            .iter()
            .any(|e| matches!(e, HostEvent::Input { .. })),
        "a late input is not an input of its tick"
    );
}
