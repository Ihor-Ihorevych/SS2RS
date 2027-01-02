//! T08-205: one visitor with many ports can neither leave a seat behind that nobody gets, nor keep others from coming in or
//! coming back. Real sockets, since it is about addresses; the time is made up.

use std::net::{SocketAddr, UdpSocket};
use std::time::Duration;

use ss2_net::protocol::{Handshake, ProtocolVersion};
use ss2_net::session::{self, Message};
use ss2_transport::{HostConfig, HostEndpoint, HostEvent, UdpTransport};

fn hs() -> Handshake {
    Handshake {
        version: ProtocolVersion::new(1, 0),
        schema_hash: 7,
    }
}

struct Rig {
    host: HostEndpoint<UdpTransport>,
    addr: SocketAddr,
    now: u64,
}

impl Rig {
    fn new() -> Self {
        let transport = UdpTransport::bind("127.0.0.1:0").unwrap();
        let addr = transport.local_addr().unwrap();
        let mut config = HostConfig::new(hs());
        config.password = Some(b"secret".to_vec());
        Self {
            host: HostEndpoint::new(transport, config),
            addr,
            now: 1_000_000,
        }
    }

    /// Says hello from `from`: the answer, if one comes, and what the host's game hears.
    fn hello(
        &mut self,
        from: &UdpSocket,
        name: &str,
        password: &str,
        token: u8,
    ) -> (Option<Message>, Vec<HostEvent>) {
        let hello = Message::Hello {
            handshake: hs(),
            mod_hash: 0,
            name: name.into(),
            password: password.into(),
            token: vec![token; 16],
        };
        from.send_to(&session::encode(&hello), self.addr).unwrap();
        let (mut heard, mut buf) = (Vec::new(), [0u8; 2048]);
        from.set_read_timeout(Some(Duration::from_millis(2)))
            .unwrap();
        for _ in 0..50 {
            self.now += 100;
            heard.extend(self.host.poll(self.now));
            if let Ok((n, _)) = from.recv_from(&mut buf) {
                return (session::decode(&buf[..n]).ok(), heard);
            }
        }
        (None, heard)
    }

    fn size(&self, of: &str) -> usize {
        let sizes = self.host.sizes();
        sizes.iter().find(|(n, _)| *n == of).unwrap().1
    }
}

fn port() -> UdpSocket {
    UdpSocket::bind("127.0.0.1:0").unwrap()
}

fn is_in(answer: &Option<Message>) -> bool {
    matches!(answer, Some(Message::Welcome { .. }))
}

fn left(heard: &[HostEvent]) -> Vec<u8> {
    let slots = heard.iter().filter_map(|e| match e {
        HostEvent::Left { slot } => Some(*slot),
        _ => None,
    });
    slots.collect()
}

/// A seat that is held for somebody ends when its token comes back under another name: the game must hear of it.
#[test]
fn a_token_used_again_under_another_name_leaves_no_ghost() {
    let mut rig = Rig::new();
    let (ann, other, bob) = (port(), port(), port());
    assert!(is_in(&rig.hello(&ann, "Ann", "secret", 1).0));
    let (answer, heard) = rig.hello(&other, "Ann", "wrong", 1);
    assert!(!is_in(&answer) && left(&heard).is_empty());
    assert_eq!(rig.size("seats held"), 1);
    let (answer, heard) = rig.hello(&bob, "Bob", "secret", 1);
    assert!(is_in(&answer));
    assert_eq!(left(&heard), [1]);
    assert_eq!((rig.size("seats held"), rig.size("held clients")), (0, 0));
}

/// Whoever is refused for too many wrong passwords leaves nothing in the table of those who get their own seat back.
#[test]
fn hellos_that_are_not_looked_at_take_nobodys_way_back() {
    let mut rig = Rig::new();
    let (ann, other) = (port(), port());
    assert!(is_in(&rig.hello(&ann, "Ann", "secret", 1).0));
    for n in 0..10 {
        rig.hello(&port(), &format!("Guess {n}"), "wrong", 2);
    }
    rig.hello(&other, "Ann", "wrong", 1);
    assert_eq!(rig.size("seats held"), 1);
    for _ in 0..70 {
        assert!(!is_in(&rig.hello(&port(), "Ann", "wrong", 3).0));
    }
    assert_eq!(rig.size("session preferred"), 0);
    let (answer, heard) = rig.hello(&port(), "Ann", "secret", 1);
    assert!(is_in(&answer));
    assert!(
        heard.contains(&HostEvent::Rejoined { slot: 1 }),
        "{heard:?}"
    );
}

/// Somebody who is kept out and comes from ever new ports does not fill the table of addresses.
#[test]
fn those_who_are_thrown_out_are_not_all_remembered() {
    let mut rig = Rig::new();
    let mut came = 0;
    for n in 0..2_000 {
        // The system may give a port out again that was thrown out a moment ago: that one stays out, rightly.
        if is_in(&rig.hello(&port(), &format!("Pest {n}"), "secret", 5).0) {
            rig.host.kick(1, "out");
            came += 1;
        }
        if came == 300 {
            break;
        }
    }
    assert_eq!(came, 300);
    assert!(rig.size("kicked") <= 256 && rig.size("transport peers") <= 260);
}
