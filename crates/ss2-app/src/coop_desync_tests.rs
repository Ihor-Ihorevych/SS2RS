//! The desync detector at work (T08-046): a scripted co-op session on the synthetic test room, a host `PlaySession` and
//! a replica `PlaySession` joined through the real endpoints, over the loopback and over a lossy link; once the stream
//! has settled, the replica must agree with the host field by field ([`first_difference`]), the snapshots must be
//! byte-identical to what the host sent, and the bandwidth must be sane.

use std::cell::RefCell;
use std::sync::Arc;

use ss2_core::math::Mat4;
use ss2_game::coop::{CoopHost, CoopReplica, NetInput, PlayerSlot, held};
use ss2_game::play::PlaySession;
use ss2_game::play::coop_debug::first_difference;
use ss2_net::netsim::LinkConfig;
use ss2_sim::{EntityId, Record, RecordValue, Transform};
use ss2_transport::{Impaired, LoopbackNet, Transport};
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use super::{NetClientLink, NetHostLink, client_over, host_over};
use crate::coop_runtime::{ClientRuntime, ConnState, HostRuntime};

const DT: f32 = 1.0 / 60.0;
const FRAME_US: u64 = 16_667;
const LEVEL: &str = "test_room";

fn session() -> PlaySession {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    PlaySession::new(room, physics)
}

fn puppet(id: u32, at: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Target".into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
    .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
}

fn item(id: u32, at: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "SHealthItemMEntity")
    }
    .member(
        "CEntityProperties",
        "4",
        RecordValue::Text("SHealthItemMEntity".into()),
    )
    .member("CEntity", "1", RecordValue::Int(id.into()))
}

fn door(id: u32, at: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "SDoorEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Door".into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SDoorProperties", "13", RecordValue::Int(0))
    .member("SDoorProperties", "8", RecordValue::Float(1.0))
    .member("SDoorProperties", "17", RecordValue::Int(0))
    .member("SDoorProperties", "9", RecordValue::Text("Open".into()))
}

/// The host's game, remembering every snapshot it made for the client.
struct RecHost<'a> {
    s: &'a mut PlaySession,
    sent: RefCell<Vec<Vec<u8>>>,
}

impl CoopHost for RecHost<'_> {
    fn add_player(&mut self, slot: PlayerSlot, name: &str) -> bool {
        self.s.add_player(slot, name)
    }
    fn remove_player(&mut self, slot: PlayerSlot) {
        self.s.remove_player(slot);
    }
    fn step(&mut self, inputs: &[(PlayerSlot, NetInput)], dt: f32) {
        self.s.step(inputs, dt);
    }
    fn snapshot(&self, viewer: PlayerSlot) -> Vec<u8> {
        let b = self.s.snapshot(viewer);
        self.sent.borrow_mut().push(b.clone());
        b
    }
    fn take_events(&mut self) -> Vec<Vec<u8>> {
        self.s.take_events()
    }
}

/// The client's game, remembering every snapshot it was handed.
struct RecReplica<'a> {
    s: &'a mut PlaySession,
    got: Vec<Vec<u8>>,
}

impl CoopReplica for RecReplica<'_> {
    fn become_replica(&mut self, local: PlayerSlot) {
        self.s.become_replica(local);
    }
    fn predict(&mut self, tick: u32, input: &NetInput, dt: f32) {
        self.s.predict(tick, input, dt);
    }
    fn apply_snapshot(&mut self, tick: u32, acked: u32, bytes: &[u8]) {
        self.got.push(bytes.to_vec());
        self.s.apply_snapshot(tick, acked, bytes);
    }
    fn apply_event(&mut self, bytes: &[u8]) {
        self.s.apply_event(bytes);
    }
}

/// What the script made the host do, so a test that proves nothing is noticed.
#[derive(Default, Debug)]
struct Happened {
    enemy_killed: bool,
    item_taken: bool,
    door_opened: bool,
    max_remote_travel: f32,
}

struct Outcome {
    difference: Option<String>,
    happened: Happened,
    host_out_per_sec: f64,
    client_out_per_sec: f64,
    snapshots_got: usize,
}

fn run_script<T: Transport>(
    mut hrt: HostRuntime<NetHostLink<T>>,
    mut crt: ClientRuntime<NetClientLink<T>>,
    settle_frames: usize,
) -> Outcome {
    let records = [
        puppet(1, [3.0, 0.0, -4.0]),
        puppet(2, [-2.5, 0.0, -6.25]),
        puppet(3, [1.0, 0.0, -9.0]),
        item(4, [2.0, 0.5, -2.0]),
        door(6, [0.0, 0.0, -5.0]),
    ];
    let (mut host, mut replica) = (session(), session());
    host.gameplay_mut().spawn_records(&records);
    replica.gameplay_mut().spawn_records(&records);
    let door_id = host.gameplay().doors().next().expect("a door").0;
    host.gameplay_mut().set_door_anim_len(door_id, 1.0);
    let walker = EntityId::from_u64(1);

    let mut hg = RecHost {
        s: &mut host,
        sent: RefCell::default(),
    };
    let mut cg = RecReplica {
        s: &mut replica,
        got: Vec::new(),
    };
    let mut now = 0u64;
    let mut happened = Happened::default();
    let mut start = None;
    let total = 420;
    let mut item_pos = None;
    for f in 0..total + settle_frames {
        now += FRAME_US;
        let scripted = f < total;
        let t = f as f32;
        // The host's own player walks a square and turns.
        let host_in = if scripted {
            NetInput {
                movement: [0, 0, if (40..140).contains(&f) { 100 } else { 0 }],
                yaw: 0.004 * t,
                pitch: 0.1 * (t * 0.02).sin(),
                ..NetInput::default()
            }
        } else {
            NetInput {
                yaw: 0.004 * total as f32,
                ..NetInput::default()
            }
        };
        // The client strafes, runs, jumps once and fires for a while.
        let mut buttons = 0;
        if (100..160).contains(&f) {
            buttons |= held::FIRE;
        }
        if f == 200 {
            buttons |= held::JUMP;
        }
        let client_in = if scripted {
            NetInput {
                movement: [
                    if (30..90).contains(&f) { 127 } else { 0 },
                    0,
                    if (90..200).contains(&f) { 90 } else { 0 },
                ],
                yaw: -0.003 * t,
                pitch: 0.05,
                buttons,
                ..NetInput::default()
            }
        } else {
            NetInput {
                yaw: -0.003 * total as f32,
                pitch: 0.05,
                ..NetInput::default()
            }
        };

        // The "AI": enemy 1 walks to and fro, and is shot dead at frame 260; enemy 2 loses health on the way.
        if scripted && hg.s.seat_count() > 1 {
            let g = hg.s.gameplay_mut();
            if f < 260 {
                if let Some(p) = g.puppet_mut(walker) {
                    let x = 3.0 + 2.0 * (t * 0.03).sin();
                    p.position.x = x;
                    p.model_transform = Mat4::from_translation(p.position);
                }
            } else if f == 260 {
                if let Some(p) = g.puppet_mut(walker) {
                    p.health = 0.0;
                    p.alive = false;
                }
                g.sync_deaths();
                happened.enemy_killed = true;
            }
            if f == 150
                && let Some(p) = g.puppet_mut(EntityId::from_u64(2))
            {
                p.health = 60.0;
            }
            if f == 300 {
                g.door_open(door_id);
                happened.door_opened = true;
            }
        }
        // T08-055: a kick now hurts the seat it touched, so a puppet left alive would keep
        // wounding it through the settle and the end state would depend on the moment the run
        // stops: what is left of the foes goes down as the settle begins.
        if f == total && hg.s.seat_count() > 1 {
            let g = hg.s.gameplay_mut();
            for id in [2, 3] {
                if let Some(p) = g.puppet_mut(EntityId::from_u64(id)) {
                    p.health = 0.0;
                    p.alive = false;
                }
            }
            g.sync_deaths();
        }
        // Once the client is seated, a health pickup lies at its feet, and the host's weapon says what is in hand.
        if start.is_none() && hg.s.seat_count() > 1 {
            start = Some(f);
            let feet = hg.s.player_info(PlayerSlot(1)).unwrap().feet;
            let at = [feet.x, feet.y + 0.3, feet.z];
            item_pos = Some(at);
            hg.s.gameplay_mut().spawn_records(&[item(5, at)]);
            hg.s.set_held_weapon(PlayerSlot(1), Some(3));
            hg.s.set_held_weapon(PlayerSlot(0), Some(2));
        }
        if let Some(at) = item_pos
            && !happened.item_taken
            && hg.s.gameplay().item_count() == 1
            && f > start.unwrap_or(0) + 2
        {
            happened.item_taken = true;
            let _ = at;
        }

        hrt.frame(&mut hg, &host_in, DT, now);
        crt.frame(&mut cg, &client_in, DT, now);
        if let Some(i) = hg.s.player_info(PlayerSlot(1)) {
            happened.max_remote_travel = happened.max_remote_travel.max(i.feet.length());
        }
    }
    let seconds = now as f64 / 1e6;
    let host_out = hrt.link().endpoint().stats().bytes_out_total as f64 / seconds;
    let client_out = crt.link().endpoint().stats().bytes_out_total as f64 / seconds;
    assert_eq!(*crt.state(), ConnState::Connected(PlayerSlot(1)));

    // The snapshots the client was handed are what the host made, in order.
    let sent = hg.sent.borrow();
    let mut at = 0;
    for (n, got) in cg.got.iter().enumerate() {
        let Some(k) = sent[at..].iter().position(|s| s == got) else {
            panic!(
                "snapshot #{n} the client got ({} bytes) is not what the host sent, or is out of order",
                got.len()
            );
        };
        at += k;
    }
    let snapshots_got = cg.got.len();
    drop(sent);
    let difference = first_difference(hg.s, cg.s);
    Outcome {
        difference,
        happened,
        host_out_per_sec: host_out,
        client_out_per_sec: client_out,
        snapshots_got,
    }
}

fn report(name: &str, o: &Outcome) {
    eprintln!(
        "T08-046 {name}: host -> client {:.1} kB/s, client -> host {:.1} kB/s, {} snapshots, script {:?}",
        o.host_out_per_sec / 1000.0,
        o.client_out_per_sec / 1000.0,
        o.snapshots_got,
        o.happened
    );
}

fn check(o: &Outcome) {
    assert!(o.happened.enemy_killed, "{:?}", o.happened);
    assert!(
        o.happened.max_remote_travel > 2.0,
        "the client's player moved: {:?}",
        o.happened
    );
    assert!(o.snapshots_got > 100);
    assert!(o.host_out_per_sec < 100_000.0, "{}", o.host_out_per_sec);
    assert!(o.client_out_per_sec < 100_000.0, "{}", o.client_out_per_sec);
    if let Some(d) = &o.difference {
        panic!("the replica differs from the host: {d}");
    }
}

#[test]
fn the_replica_matches_the_host_after_a_scripted_session_over_the_loopback() {
    let (ht, ct) = LoopbackNet::pair();
    let server = ht.peer_id();
    let hrt = host_over(ht);
    let crt = client_over(ct, server, "Ann", 0);
    let o = run_script(hrt, crt, 240);
    report("loopback", &o);
    check(&o);
}

#[test]
fn the_replica_matches_the_host_after_a_scripted_session_over_a_lossy_link() {
    let link = LinkConfig {
        latency_us: 50_000,
        jitter_us: 5_000,
        loss_ppm: 25_000,
        ..LinkConfig::default()
    };
    let (ht, ct) = LoopbackNet::pair();
    let server = ht.peer_id();
    let hrt = host_over(Impaired::new(ht, link.clone(), 21));
    let crt = client_over(Impaired::new(ct, link, 22), server, "Ann", 0);
    let o = run_script(hrt, crt, 960);
    report("100 ms, 5 % loss", &o);
    check(&o);
}

#[test]
fn the_replica_matches_the_host_over_crowded_wireless() {
    // Jitter, 5 % loss and reordering on each leg, for several seeds.
    for seed in [1_u64, 2, 3] {
        let (ht, ct) = LoopbackNet::pair();
        let server = ht.peer_id();
        let hrt = host_over(Impaired::new(ht, LinkConfig::bad_wifi(), seed));
        let crt = client_over(
            Impaired::new(ct, LinkConfig::bad_wifi(), seed + 100),
            server,
            "Ann",
            0,
        );
        let o = run_script(hrt, crt, 960);
        report(&format!("bad wifi, seed {seed}"), &o);
        check(&o);
    }
}
