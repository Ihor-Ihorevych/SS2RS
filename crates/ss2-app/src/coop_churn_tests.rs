//! A host that runs for days (T08-029b): the loop and a real game (the test room, no game data) after guests came and went
//! thousands of times. The link is a script, so the rounds cost nothing but the game's own steps; the transport's tables
//! are counted by `ss2-transport/tests/churn.rs`.

use std::sync::Arc;

use super::*;
use ss2_game::coop::NetInput;
use ss2_game::play::PlaySession;
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

#[derive(Default)]
struct Script {
    incoming: Vec<HostLinkEvent>,
    kicked: u32,
    sent: u64,
}

impl HostLink for Script {
    fn poll(&mut self, _now_us: u64) -> Vec<HostLinkEvent> {
        std::mem::take(&mut self.incoming)
    }
    fn send_snapshot(&mut self, _slot: u8, _tick: u32, _acked: u32, bytes: &[u8]) {
        self.sent += bytes.len() as u64;
    }
    fn send_event(&mut self, _bytes: &[u8]) {}
    fn kick(&mut self, _slot: u8, _reason: &str) {
        self.kicked += 1;
    }
    fn flush(&mut self, _now_us: u64) {}
}

fn session() -> PlaySession {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    PlaySession::new(room, physics)
}

fn input(tick: u32) -> HostLinkEvent {
    let bytes = encode_input(&NetInput {
        yaw: tick as f32 * 0.01,
        movement: [0, 0, 100],
        ..NetInput::default()
    });
    HostLinkEvent::Input {
        slot: 0,
        tick,
        bytes: bytes.to_vec(),
    }
}

struct Rig {
    rt: HostRuntime<Script>,
    game: PlaySession,
    now: u64,
}

impl Rig {
    fn new() -> Self {
        let mut game = session();
        let mut rt = HostRuntime::new(Script::default());
        rt.begin_level(&mut game, "test room");
        Self { rt, game, now: 0 }
    }

    /// Frames of the dedicated server: it steps, and drops what nobody looks at (`app_dedicated`).
    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.now += 16_667;
            self.rt
                .frame(&mut self.game, &NetInput::default(), 1.0 / 60.0, self.now);
            let _ = self.game.take_combat_fx();
            let _ = self.game.gameplay_mut().take_effect_events();
        }
    }

    fn push(&mut self, event: HostLinkEvent) {
        self.rt.link_mut().incoming.push(event);
    }

    /// The lists of the loop and of the game, by name.
    fn sizes(&self) -> Vec<(String, usize)> {
        let mut all: Vec<(String, usize)> = self
            .rt
            .sizes()
            .into_iter()
            .chain(self.game.sizes())
            .map(|(n, v)| (n.to_owned(), v))
            .collect();
        all.push(("seats".into(), self.game.seat_count()));
        all
    }
}

/// One guest: comes in, loads, plays a while, says things, and leaves in one of the ways of the list.
fn one_guest(rig: &mut Rig, round: usize) {
    let slot = 1 + (round % 3) as u8;
    let name = ["Ann", "Bob", "Cy", "Dee"][round % 4];
    rig.push(HostLinkEvent::Joined {
        slot,
        name: name.to_owned(),
    });
    rig.frames(2);
    let stamp = rig.rt.level().map_or(0, |l| l.counter);
    rig.push(HostLinkEvent::Ready { slot, stamp });
    for tick in 1..=8u32 {
        let mut e = input(tick);
        if let HostLinkEvent::Input { slot: s, .. } = &mut e {
            *s = slot;
        }
        rig.push(e);
        if tick % 4 == 0 {
            rig.push(HostLinkEvent::Said {
                slot,
                bytes: format!("hello {round}").into_bytes(),
            });
        }
        rig.frames(3);
    }
    match round % 4 {
        // Goodbye, or silence and the end of the hold: the host hears of it as a Left either way.
        0..=2 => rig.push(HostLinkEvent::Left { slot }),
        // Back with the same seat, and then gone.
        _ => {
            rig.push(HostLinkEvent::Rejoined { slot });
            rig.frames(2);
            rig.push(HostLinkEvent::Left { slot });
        }
    }
    rig.frames(2);
}

#[test]
fn a_thousand_guests_come_and_go_and_the_loop_and_the_game_keep_nothing() {
    let mut rig = Rig::new();
    rig.frames(5);
    // Warm: a few rounds, so what is made once is made.
    for round in 0..8 {
        one_guest(&mut rig, round);
    }
    let after_warm = rig.sizes();
    assert!(
        after_warm.iter().any(|(n, v)| n == "seats" && *v == 1),
        "only the host's own seat is left: {after_warm:?}"
    );
    for round in 8..1000 {
        one_guest(&mut rig, round);
        if round % 100 == 0 {
            let now = rig.sizes();
            for ((name, then), (_, v)) in after_warm.iter().zip(&now) {
                assert!(v <= then, "round {round}: {name} grew from {then} to {v}");
            }
        }
    }
    let end = rig.sizes();
    for ((name, then), (_, v)) in after_warm.iter().zip(&end) {
        assert!(v <= then, "{name} grew from {then} to {v}: {end:?}");
    }
    assert_eq!(rig.game.seat_count(), 1);
    assert_eq!(rig.rt.clients().count(), 0);
}

/// A guest who says things without end while the app loads a level or shows the statistics: the host keeps a few, not all.
#[test]
fn a_guest_who_never_stops_talking_does_not_fill_the_host_while_it_is_busy() {
    let mut rig = Rig::new();
    rig.push(HostLinkEvent::Joined {
        slot: 1,
        name: "Ann".into(),
    });
    rig.frames(2);
    for batch in 0..50 {
        for _ in 0..1000 {
            rig.push(HostLinkEvent::Said {
                slot: 1,
                bytes: vec![b'x'; 700],
            });
        }
        let incoming = std::mem::take(&mut rig.rt.link_mut().incoming);
        rig.rt.link_mut().incoming = incoming;
        // The app is not playing: it only keeps the connections alive.
        rig.now += 16_667 * 60;
        rig.rt.idle(rig.now);
        let waiting = rig
            .rt
            .sizes()
            .iter()
            .find(|(n, _)| *n == "deferred link events")
            .unwrap()
            .1;
        assert!(
            waiting <= 64,
            "batch {batch}: {waiting} events wait for the next frame"
        );
    }
    // Back at play: what he said is told within the rate, and the host goes on.
    rig.frames(10);
    assert_eq!(rig.game.seat_count(), 2);
}

/// T08-205: while the host loads or shows the statistics, people who come and go leave nothing behind, and those who were
/// there before, or stay, are not lost.
#[test]
fn guests_who_come_and_go_while_the_host_waits_leave_nothing() {
    let joined = |slot, name: &str| HostLinkEvent::Joined {
        slot,
        name: name.to_owned(),
    };
    let mut rig = Rig::new();
    rig.push(joined(1, "Ann"));
    rig.frames(2);
    rig.push(HostLinkEvent::Left { slot: 1 });
    for n in 0..1_000 {
        rig.push(joined(1, &format!("Nobody {n}")));
        rig.push(HostLinkEvent::Ready { slot: 1, stamp: 1 });
        rig.push(HostLinkEvent::Left { slot: 1 });
        rig.push(HostLinkEvent::Rejoined { slot: 2 });
    }
    rig.push(joined(1, "Bob"));
    rig.now += 16_667;
    rig.rt.idle(rig.now);
    let waiting = rig.rt.sizes().into_iter().map(|(_, n)| n).max();
    assert!(waiting <= Some(4), "{:?}", rig.rt.sizes());
    rig.frames(2);
    assert_eq!(rig.game.seat_count(), 2);
    assert_eq!(rig.game.player_name(PlayerSlot(1)), Some("Bob"));
}
