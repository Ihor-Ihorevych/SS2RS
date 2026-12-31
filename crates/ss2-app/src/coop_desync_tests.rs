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

/// A treasure: it goes for everybody when taken, as the host alone has this item (a pack that stays would not).
fn item(id: u32, at: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "STreasureItemSEntity")
    }
    .member(
        "CEntityProperties",
        "4",
        RecordValue::Text("STreasureItemSEntity".into()),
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
    fn set_client_ack(&mut self, slot: u8, send_tick: u32, acked: &[u32]) {
        self.s.set_client_ack(slot, send_tick, acked);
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
    /// The client's game at the end, and the snapshots it got.
    replica: PlaySession,
    got: Vec<Vec<u8>>,
    difference: Option<String>,
    happened: Happened,
    host_out_per_sec: f64,
    client_out_per_sec: f64,
    snapshots_got: usize,
}

/// What stands in the room.
fn things() -> [Record; 5] {
    [
        puppet(1, [3.0, 0.0, -4.0]),
        puppet(2, [-2.5, 0.0, -6.25]),
        puppet(3, [1.0, 0.0, -9.0]),
        item(4, [2.0, 0.5, -2.0]),
        door(6, [0.0, 0.0, -5.0]),
    ]
}

fn run_script<T: Transport>(
    mut hrt: HostRuntime<NetHostLink<T>>,
    mut crt: ClientRuntime<NetClientLink<T>>,
    settle_frames: usize,
) -> Outcome {
    let records = things();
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
            // T09-322: the puppets keep hunting the player who is left (before, a dead player made them
            // all forget their foe), so any that is still alive goes down, not only the two named.
            let alive: Vec<EntityId> = g.alive_puppets().map(|p| p.entity).collect();
            for id in alive {
                if let Some(p) = g.puppet_mut(id) {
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
    let got = cg.got;
    Outcome {
        replica,
        got,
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

/// A client joins a host with `total` puppets over a link with `link` each way; returns the frames (60 Hz, from the first
/// datagram, handshake included) until the client's replica holds every puppet, and the host's bytes sent in that time.
fn run_join(total: usize, link: LinkConfig, seed: u64) -> (u32, u64, usize) {
    let (ht, ct) = LoopbackNet::pair();
    let server = ht.peer_id();
    let mut hrt = host_over(Impaired::new(ht, link.clone(), seed));
    let mut crt = client_over(Impaired::new(ct, link, seed + 100), server, "Ann", 0);
    let (mut host, mut replica) = (session(), session());
    let records: Vec<Record> = (0..total)
        .map(|i| {
            let r = 12.0 + (i % 60) as f32 * 4.0;
            let a = i as f32 * 0.9;
            puppet(1000 + i as u32, [r * a.cos(), 0.0, r * a.sin()])
        })
        .collect();
    host.gameplay_mut().spawn_records(&records);
    replica.gameplay_mut().spawn_records(&records);
    // The host's puppets stand 1.5 m from where the replica has them: the replica has the world
    // once every one of them is where the host has it.
    let ids: Vec<EntityId> = host.gameplay().alive_puppets().map(|p| p.entity).collect();
    assert_eq!(ids.len(), total);
    for id in &ids {
        host.gameplay_mut().puppet_mut(*id).unwrap().position.x += 1.5;
    }
    let mut hg = RecHost {
        s: &mut host,
        sent: RefCell::default(),
    };
    let mut cg = RecReplica {
        s: &mut replica,
        got: Vec::new(),
    };
    let mut now = 0u64;
    let mut joined_at = None;
    for f in 0..1200u32 {
        now += FRAME_US;
        hrt.frame(&mut hg, &NetInput::default(), DT, now);
        crt.frame(&mut cg, &NetInput::default(), DT, now);
        if joined_at.is_none() && hg.s.seat_count() > 1 {
            joined_at = Some(f);
        }
        if let Some(j) = joined_at
            && cg.s.is_replica()
            && ids.iter().all(|id| {
                match (hg.s.gameplay().puppet(*id), cg.s.gameplay().puppet(*id)) {
                    (Some(h), Some(r)) => (h.position - r.position).length() < 0.05,
                    _ => false,
                }
            })
        {
            let bytes = hrt.link().endpoint().stats().bytes_out_total;
            let _ = j;
            return (f, bytes, cg.got.len());
        }
    }
    panic!("the client never got the world");
}

#[test]
fn a_client_joining_a_horde_of_800_over_a_lossy_link_has_the_world_in_time() {
    let link = LinkConfig {
        latency_us: 50_000,
        jitter_us: 5_000,
        loss_ppm: 50_000,
        ..LinkConfig::default()
    };
    for seed in [31_u64, 32, 33] {
        let (ticks, bytes, snaps) = run_join(800, link.clone(), seed);
        eprintln!(
            "T08-056 join, 800 puppets, 100 ms RTT, 5 % loss, seed {seed}: world {ticks} ticks after connecting ({:.2} s), host sent {bytes} B, client applied {snaps} snapshots",
            f64::from(ticks) / 60.0
        );
        assert!(ticks <= 180, "joining took {ticks} ticks");
    }
}

/// T08-025b: a game that was recorded on a bad line and is played back tells the game the same snapshots in the same order and
/// steps the same inputs, so the player's body, the characters and the door end where they ended.
#[test]
fn a_recorded_game_plays_back_as_it_was() {
    use crate::coop_tape::{Player, Recorder};
    let out = crate::coop_tape::tests::Shared::default();
    let (ht, ct) = LoopbackNet::pair();
    let server = ht.peer_id();
    let hrt = host_over(Impaired::new(ht, LinkConfig::bad_wifi(), 5));
    let mut crt = client_over(
        Impaired::new(ct, LinkConfig::bad_wifi(), 6),
        server,
        "Ann",
        0,
    );
    let recorder = Recorder::over(Box::new(out.clone()), "test".into(), "Ann").unwrap();
    crt.link_mut().record(recorder);
    let was = run_script(hrt, crt, 300);
    let file = out.0.lock().unwrap().clone();
    let raw: usize = was.got.iter().map(Vec::len).sum();
    eprintln!(
        "T08-025b: 12 s are {} B, of {raw} B of snapshots",
        file.len()
    );

    let player = Player::parse(&file).unwrap();
    assert_eq!(player.name(), "Ann");
    let (_nobody, ct) = LoopbackNet::pair();
    let mut crt = client_over(ct, server, "Ann", 0);
    crt.link_mut().play(player);
    let mut now_replica = session();
    now_replica.gameplay_mut().spawn_records(&things());
    let mut cg = RecReplica {
        s: &mut now_replica,
        got: Vec::new(),
    };
    // At another frame rate than it was recorded at, with the watcher's own keys down.
    let dt = 1.0 / 97.0;
    let own = NetInput {
        movement: [127, 0, -127],
        buttons: held::FIRE,
        ..NetInput::default()
    };
    let mut frames = 0u64;
    while !matches!(crt.state(), ConnState::Lost(_)) {
        frames += 1;
        assert!(frames < 97 * 60, "it comes to an end");
        crt.frame(&mut cg, &own, dt, frames * 10_309);
    }
    assert_eq!(cg.got.len(), was.got.len());
    assert!(cg.got == was.got, "the same snapshots");
    let (then, now) = (&was.replica, &now_replica);
    let feet = |s: &PlaySession| s.player_info(PlayerSlot(1)).unwrap().feet;
    assert!(feet(then).distance(feet(now)) < 1.0e-3);
    for p in then.gameplay().alive_puppets() {
        let q = now.gameplay().puppet(p.entity).unwrap();
        assert!(p.position.distance(q.position) < 1.0e-3);
        assert_eq!(p.health, q.health);
    }
    assert_eq!(first_difference(then, now), None);
}
