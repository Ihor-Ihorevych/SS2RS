//! T08-130: somebody says hello under another's address. The host cannot tell, but it must not pour its game over the one
//! who really lives there: a newcomer gets little until he has confirmed something that only its receiver can know.

use ss2_net::protocol::{Handshake, ProtocolVersion};
use ss2_net::session::{self, Message};
use ss2_transport::wire::{self, Wire};
use ss2_transport::{
    ClientConfig, ClientEndpoint, ClientEvent, HostConfig, HostEndpoint, HostEvent, Impairment,
    LoopbackNet, Transport,
};

fn hs() -> Handshake {
    Handshake {
        version: ProtocolVersion::new(1, 0),
        schema_hash: 7,
    }
}

fn hello() -> Vec<u8> {
    session::encode(&Message::Hello {
        handshake: hs(),
        mod_hash: 0,
        name: "Somebody".to_owned(),
        password: Vec::new(),
        token: vec![9; 16],
    })
}

/// What reaches the victim in 90 s of a game with an event a tick and a snapshot every second one, when `forged` is sent
/// once under its address: bytes, datagrams.
fn poured(forged: &[Vec<u8>]) -> (usize, usize) {
    let net = LoopbackNet::new();
    let node = net.node();
    let server = node.peer_id();
    let mut host = HostEndpoint::new(node, HostConfig::new(hs()));
    let mut victim = net.node();
    for bytes in forged {
        victim.send(server, bytes).unwrap();
    }
    let (mut bytes, mut datagrams) = (0, 0);
    for tick in 0..90 * 60u32 {
        let now = u64::from(tick) * 16_667;
        host.set_tick(tick);
        host.poll(now);
        host.send_event(&[7; 40]);
        if tick % 2 == 0 {
            host.send_snapshot(1, tick, 0, &vec![tick as u8; 6000]);
        }
        host.flush(now);
        while let Some((_, b)) = victim.recv() {
            bytes += b.len();
            datagrams += 1;
        }
    }
    (bytes, datagrams)
}

#[test]
fn a_forged_hello_brings_its_victim_little() {
    let hello = hello();
    let said = hello.len();
    let (bytes, datagrams) = poured(std::slice::from_ref(&hello));
    eprintln!("one hello of {said} bytes: {bytes} bytes in {datagrams} datagrams");
    // He can forge more than the hello: whatever a client may say without having heard anything.
    let more = [
        hello,
        wire::encode(&Wire::Ready { stamp: 1 }),
        wire::encode(&Wire::Ping { client_us: 1 }),
        wire::encode(&Wire::EventAck { seq: u64::MAX }),
        wire::encode(&Wire::SnapshotAck {
            tick: u32::MAX,
            recent: u64::MAX,
        }),
    ];
    let said_more: usize = more.iter().map(Vec::len).sum();
    let (more_bytes, more_datagrams) = poured(&more);
    eprintln!("{said_more} bytes: {more_bytes} bytes in {more_datagrams} datagrams");
    assert!(bytes <= 40 * said, "{bytes} for {said}");
    assert!(more_bytes <= 40 * said_more, "{more_bytes} for {said_more}");
}

/// He keeps the seat alive with pings and guesses at confirmations, in a game where nothing happens but the one event every
/// newcomer gets: the host sends hardly more than it is sent.
#[test]
fn a_forger_who_goes_on_gets_no_more_out_than_he_puts_in() {
    let net = LoopbackNet::new();
    let node = net.node();
    let server = node.peer_id();
    let mut host = HostEndpoint::new(node, HostConfig::new(hs()));
    let mut victim = net.node();
    let (mut said, mut got) = (0, 0);
    let mut say = |victim: &mut ss2_transport::LoopbackTransport, bytes: &[u8]| {
        victim.send(server, bytes).unwrap();
        said += bytes.len();
    };
    say(&mut victim, &hello());
    host.poll(0);
    host.send_event(b"the level");
    for tick in 1..60 * 60u32 {
        let now = u64::from(tick) * 16_667;
        say(&mut victim, &wire::encode(&Wire::Ping { client_us: 1 }));
        for seq in [1, u64::from(tick), u64::MAX] {
            say(&mut victim, &wire::encode(&Wire::EventAck { seq }));
        }
        say(
            &mut victim,
            &wire::encode(&Wire::SnapshotAck { tick, recent: 1 }),
        );
        host.set_tick(tick);
        host.poll(now);
        host.send_snapshot(1, tick, 0, &[7; 6000]);
        host.flush(now);
        while let Some((_, b)) = victim.recv() {
            got += b.len();
        }
    }
    assert!(got <= said, "{got} for {said}");
}

#[test]
fn a_seat_is_not_held_for_one_who_never_answered() {
    let net = LoopbackNet::new();
    let node = net.node();
    let server = node.peer_id();
    let mut host = HostEndpoint::new(node, HostConfig::new(hs()));
    net.node().send(server, &hello()).unwrap();
    let mut events = host.poll(0);
    host.send_event(b"the level");
    for ms in (0..12_000u64).step_by(100) {
        host.flush(ms * 1000);
        events.extend(host.poll(ms * 1000));
    }
    let name = "Somebody".to_owned();
    assert_eq!(
        events,
        [
            HostEvent::Joined { slot: 1, name },
            HostEvent::Left { slot: 1 }
        ],
        "free again after the timeout, not a minute later"
    );
    assert_eq!(host.stats().held_seats, 0);
}

/// Three datagrams of ten are lost both ways: once he knows he is in, the newcomer has everything within a second. (Of 6000
/// such lines 1 in 125 takes up to two seconds: the word of his seat was lost several times, and each try waits longer.)
#[test]
fn an_honest_newcomer_is_let_in_over_a_bad_line() {
    let mut took = Vec::new();
    for seed in 1..=200 {
        let net = LoopbackNet::with_impairment(Impairment {
            loss_permille: 300,
            seed,
            ..Impairment::default()
        });
        let (node, mine) = (net.node(), net.node());
        let server = node.peer_id();
        let mut host = HostEndpoint::new(node, HostConfig::new(hs()));
        let mut client = ClientEndpoint::connect(mine, server, ClientConfig::new(hs(), "Sam"), 0);
        let (mut heard, mut connected, mut there) = (Vec::new(), None, None);
        for tick in 1..1800u32 {
            let now = u64::from(tick) * 16_667;
            for event in host.poll(now) {
                if matches!(event, HostEvent::Joined { .. }) {
                    host.send_event(b"the level");
                    host.send_event(b"a door");
                }
            }
            host.send_snapshot(1, tick, 0, &[7; 3000]);
            host.flush(now);
            for event in client.poll(now) {
                match event {
                    ClientEvent::Connected { .. } => connected = Some(tick),
                    ClientEvent::Event { bytes, .. } => heard.push(bytes),
                    ClientEvent::Snapshot { .. } => {
                        there.get_or_insert(tick);
                    }
                    _ => {}
                }
            }
            client.flush(now);
            if there.is_some() && heard.len() == 2 {
                break;
            }
        }
        assert_eq!(heard, [b"the level".to_vec(), b"a door".to_vec()], "{seed}");
        took.push(there.expect("a snapshot") - connected.expect("a seat"));
    }
    took.sort_unstable();
    let (most, slowest) = (took[189], took[199]);
    eprintln!("19 of 20 were in after {most} ticks, the slowest after {slowest}");
    assert!(most <= 30 && slowest <= 120, "{most}, {slowest} ticks");
}
