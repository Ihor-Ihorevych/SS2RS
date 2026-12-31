//! T13-041: a host that refuses a guest because the mods differ counts each address once, so the app can log "somebody was refused
//! for the mods" without a line for every hello the guest repeats.

use ss2_net::protocol::{Handshake, ProtocolVersion};
use ss2_net::session::{self, Message};
use ss2_transport::{
    ClientConfig, ClientEndpoint, ClientEvent, HostConfig, HostEndpoint, LoopbackNet, Transport,
};

fn hs() -> Handshake {
    Handshake {
        version: ProtocolVersion::new(1, 0),
        schema_hash: 7,
    }
}

fn hello(mod_hash: u64, name: &str) -> Vec<u8> {
    session::encode(&Message::Hello {
        handshake: hs(),
        mod_hash,
        name: name.to_owned(),
        password: Vec::new(),
        token: vec![9; 16],
    })
}

#[test]
fn a_guest_with_other_mods_is_counted_once_however_often_it_asks() {
    let net = LoopbackNet::new();
    let node = net.node();
    let server = node.peer_id();
    let mut cfg = HostConfig::new(hs());
    cfg.mod_hash = 5;
    let mut host = HostEndpoint::new(node, cfg);
    let mut now = 0u64;
    let mut step = |host: &mut HostEndpoint<_>| {
        now += 16_667;
        host.poll(now);
    };
    // Nobody asked yet.
    step(&mut host);
    assert_eq!(host.take_mod_refusals(), 0);
    // One guest without the host's mods asks ten times.
    let mut guest = net.node();
    for _ in 0..10 {
        guest.send(server, &hello(0, "Ann")).unwrap();
        step(&mut host);
    }
    assert_eq!(host.take_mod_refusals(), 1);
    assert_eq!(host.take_mod_refusals(), 0, "told once");
    // Another address is another guest.
    let mut other = net.node();
    other.send(server, &hello(6, "Bob")).unwrap();
    step(&mut host);
    assert_eq!(host.take_mod_refusals(), 1);
    // A guest with the right mods is no refusal, and one refused for another reason is not counted here.
    let mut right = net.node();
    right.send(server, &hello(5, "Cid")).unwrap();
    step(&mut host);
    assert_eq!(host.take_mod_refusals(), 0);
    let mut wrong_game = net.node();
    let mut other_game = hs();
    other_game.schema_hash = 8;
    wrong_game
        .send(
            server,
            &session::encode(&Message::Hello {
                handshake: other_game,
                mod_hash: 0,
                name: "Dan".to_owned(),
                password: Vec::new(),
                token: vec![9; 16],
            }),
        )
        .unwrap();
    step(&mut host);
    assert_eq!(host.take_mod_refusals(), 0);
}

/// T13-006b: the guest is told which mods the host plays with, ahead of the refusal; a crowd of made-up addresses gets ten
/// answers a second, no more; a host that says nothing (as 0.1.5) refuses as it did.
#[test]
fn a_refused_guest_is_told_which_mods_the_host_plays_with() {
    for told in [true, false] {
        let net = LoopbackNet::new();
        let node = net.node();
        let server = node.peer_id();
        let mut cfg = HostConfig::new(hs());
        cfg.mod_hash = 5;
        if told {
            cfg.mods = b"the mods".to_vec();
        }
        let mut host = HostEndpoint::new(node, cfg);
        let cfg = ClientConfig::new(hs(), "Ann");
        let mut guest = ClientEndpoint::connect(net.node(), server, cfg, 0);
        let mut now = 0;
        let mut refused = false;
        for _ in 0..30 {
            now += 16_667;
            host.poll(now);
            let events = guest.poll(now);
            refused |= (events.iter()).any(|e| matches!(e, ClientEvent::Refused { .. }));
        }
        assert!(refused);
        assert_eq!(guest.host_mods(), told.then_some(b"the mods".as_slice()));

        let mut crowd: Vec<_> = (0..50).map(|_| net.node()).collect();
        for tick in 0..60usize {
            now += 16_667;
            for (i, node) in crowd.iter_mut().enumerate() {
                let _ = node.send(server, &hello(6, &format!("P{tick}x{i}")));
            }
            host.poll(now);
        }
        let mut answers = 0;
        for node in &mut crowd {
            while let Some((_, bytes)) = node.recv() {
                answers += usize::from(bytes.ends_with(b"the mods"));
            }
        }
        assert_eq!((9..=11).contains(&answers), told, "{answers}");
    }
}
