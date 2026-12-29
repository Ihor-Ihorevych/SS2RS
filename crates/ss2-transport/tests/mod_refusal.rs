//! T13-041: a host that refuses a guest because the mods differ counts each address once, so the app can log "somebody was refused
//! for the mods" without a line for every hello the guest repeats.

use ss2_net::protocol::{Handshake, ProtocolVersion};
use ss2_net::session::{self, Message};
use ss2_transport::{HostConfig, HostEndpoint, LoopbackNet, Transport};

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
