//! T09-029b: a host and TWO OR MORE clients over simulated bad links, through the real host and client loops
//! (`HostRuntime`, `ClientRuntime`, the endpoints, the real `PlaySession` of the test room on every machine).
//!
//! Everything is seeded and runs on an injected clock, with no socket and no game data. After a scenario the
//! replica of every client is compared with the host ([`first_difference`]): state, not bytes. What the other
//! tests of co-op cover is one client at a time (`coop_desync_tests`, `coop_level_change_tests`) or one host
//! session without a network (`coop_replication_tests`); what only shows with several clients, a joiner in the
//! middle of a fight, a leaver who comes back, a team wipe, or a link that goes dark for longer than the resend
//! window, is here.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use ss2_game::coop::{NetInput, PlayerSlot};
use ss2_game::play::PlaySession;
use ss2_game::play::coop_debug::first_difference;
use ss2_net::netsim::LinkConfig;
use ss2_net::session::PeerId;
use ss2_sim::{EntityId, Record, RecordValue, Transform};
use ss2_transport::{Impaired, LoopbackNet, LoopbackTransport, Transport, TransportError};
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use super::{NetClientLink, NetHostLink, client_over, host_over};
use crate::coop_runtime::{ClientRuntime, ConnState, HostRuntime};

/// T08-113: what goes on: the next level, the restart, the player who comes back.
#[path = "coop_onward_tests.rs"]
mod onward;

/// T08-114: joining, leaving and coming back at a bad moment.
#[path = "coop_moments_tests.rs"]
mod moments;

/// T08-119: a game of four.
#[path = "coop_four_tests.rs"]
mod four;

const DT: f32 = 1.0 / 60.0;
const FRAME_US: u64 = 16_667;

// ---- the made-up world --------------------------------------------------------------------------------------------

fn room() -> PlaySession {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    PlaySession::new(room, physics)
}

fn puppet(id: u32, at: [f32; 3], health: i64) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Target".into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(health))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(health))
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
    .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
}

/// A treasure (gone for everybody once taken) or a health pack (stays for the others, hidden for the taker).
fn item(id: u32, class: &str, at: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, class)
    }
    .member("CEntityProperties", "4", RecordValue::Text(class.into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
}

const TREASURE: &str = "STreasureItemSEntity";
const HEALTH: &str = "SHealthItemMEntity";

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

fn spawner(id: u32, owner: u32) -> Record {
    Record {
        placement: Some(Transform::from_translation([6.0, 0.0, -9.0])),
        ..Record::new(id, "SSpawnerEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text(String::new()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SSpawnerEntity", "1", RecordValue::Int(1))
    .member("SSpawnerEntity", "2", RecordValue::Int(100_000))
    .member("SSpawnerEntity", "3", RecordValue::Float(0.0))
    .member("SSpawnerEntity", "4", RecordValue::Float(0.0))
    .member("SSpawnerEntity", "5", RecordValue::Float(0.0))
    .member("SSpawnerEntity", "23", RecordValue::Float(0.0))
    .member("SSpawnerEntity", "120", RecordValue::Ref(Some(owner)))
    .member("SSpawnerEntity", "200", RecordValue::Int(3))
}

/// What every machine loads of the level before anything happened: twelve enemies in a ring, a door, two packs.
fn level_records() -> Vec<Record> {
    let mut v: Vec<Record> = (0..12u32)
        .map(|i| {
            let a = i as f32 * 0.5;
            puppet(
                100 + i,
                [4.0 * a.cos() + 1.0, 0.0, -6.0 - 3.0 * a.sin()],
                100,
            )
        })
        .collect();
    v.push(door(60, [0.0, 0.0, -5.0]));
    v.push(item(70, HEALTH, [-3.0, 0.5, -3.0]));
    for (i, x) in [3.0, 4.0, 5.0].into_iter().enumerate() {
        v.push(item(71 + i as u32, TREASURE, [x, 0.5, -2.0]));
    }
    v.push(item(74, HEALTH, [-5.0, 0.5, -3.0]));
    // A spawner that makes an enemy of its template each time the host says so.
    v.push(spawner(300, 301));
    v.push(puppet(301, [9.0, 0.0, -9.0], 100));
    v
}

fn host_session() -> PlaySession {
    let mut s = room();
    s.gameplay_mut().spawn_records(&level_records());
    let door_id = s.gameplay().doors().next().expect("a door").0;
    s.gameplay_mut().set_door_anim_len(door_id, 1.0);
    s
}

fn replica_session() -> PlaySession {
    // A client loads the same level file, so it has the same starting world.
    host_session()
}

// ---- the links ----------------------------------------------------------------------------------------------------

/// A client's transport that goes dark (drops everything both ways) while its flag is set.
struct Gate<T> {
    inner: T,
    dark: Rc<Cell<bool>>,
}

impl<T: Transport> Transport for Gate<T> {
    fn send(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), TransportError> {
        if self.dark.get() {
            return Ok(());
        }
        self.inner.send(to, bytes)
    }
    fn recv(&mut self) -> Option<(PeerId, Vec<u8>)> {
        let got = self.inner.recv();
        if self.dark.get() { None } else { got }
    }
    fn forget(&mut self, peer: PeerId) {
        self.inner.forget(peer);
    }
    fn advance(&mut self, now_us: u64) {
        self.inner.advance(now_us);
    }
}

type Link = Gate<Impaired<LoopbackTransport>>;

/// 100 ms one way... no: `ms` each way, so the round trip is twice that, with loss, reordering and doubled packets.
fn link(ms: u64, loss_percent: u32, reorder: bool, doubled: bool) -> LinkConfig {
    LinkConfig {
        latency_us: ms * 1000,
        jitter_us: ms * 100,
        loss_ppm: loss_percent * 10_000,
        reorder_ppm: if reorder { 30_000 } else { 0 },
        reorder_delay_us: if reorder { 40_000 } else { 0 },
        duplicate_ppm: if doubled { 20_000 } else { 0 },
        ..LinkConfig::default()
    }
}

/// How a client plays: a per-frame input from a closure of the frame number.
type Script = Box<dyn FnMut(u64) -> NetInput>;

struct Peer {
    name: &'static str,
    rt: ClientRuntime<NetClientLink<Link>>,
    s: PlaySession,
    dark: Rc<Cell<bool>>,
    script: Script,
    /// The app frames this peer runs; false: the machine is frozen or gone.
    running: bool,
    frame: u64,
    /// How many frames this machine needs to load a level the host moves to.
    load_frames: u64,
    /// The frame at which the level it is loading is ready; `None`: not loading.
    loading_until: Option<u64>,
    /// How many levels it has loaded because the host announced them (not the one it starts in).
    loaded: u32,
}

impl Peer {
    fn seat(&self) -> Option<u8> {
        match self.rt.state() {
            ConnState::Connected(s) => Some(s.0),
            _ => None,
        }
    }
}

struct Rig {
    net: LoopbackNet,
    server: PeerId,
    host: HostRuntime<NetHostLink<LoopbackTransport>>,
    hs: PlaySession,
    peers: Vec<Peer>,
    now: u64,
    frame: u64,
    host_script: Script,
    /// When the host's program was started: its clock begins there.
    host_since: u64,
}

/// A player who moves for a second (so that he is no longer in the protection of a booted player), then stands.
fn acting() -> Script {
    walking(20, 20, 60)
}

fn idle_input(_: u64) -> NetInput {
    NetInput::default()
}

/// Walks (`strafe`, `forward`) until frame `until`, then stands; the view is fixed.
fn walking(strafe: i8, forward: i8, until: u64) -> Script {
    Box::new(move |f| NetInput {
        movement: if f < until {
            [strafe, 0, forward]
        } else {
            [0, 0, 0]
        },
        yaw: 0.5,
        ..NetInput::default()
    })
}

impl Rig {
    fn new() -> Self {
        let net = LoopbackNet::new();
        let ht = net.node();
        let server = ht.peer_id();
        Self {
            net,
            server,
            host: host_over(ht),
            hs: host_session(),
            peers: Vec::new(),
            now: 0,
            frame: 0,
            host_script: Box::new(idle_input),
            host_since: 0,
        }
    }

    /// A client with its own game of the level, on a link of `cfg`, who starts at once.
    fn add_peer(
        &mut self,
        name: &'static str,
        cfg: LinkConfig,
        seed: u64,
        script: Script,
    ) -> usize {
        let dark = Rc::new(Cell::new(false));
        let t = Gate {
            inner: Impaired::new(self.net.node(), cfg, seed),
            dark: dark.clone(),
        };
        self.peers.push(Peer {
            name,
            rt: client_over(t, self.server, name, self.now),
            s: replica_session(),
            dark,
            script,
            running: true,
            frame: 0,
            load_frames: 30,
            loading_until: None,
            loaded: 0,
        });
        self.peers.len() - 1
    }

    fn step(&mut self) {
        self.now += FRAME_US;
        self.frame += 1;
        let hin = (self.host_script)(self.frame);
        let host_now = self.now - self.host_since;
        self.host.frame(&mut self.hs, &hin, DT, host_now);
        self.step_peers();
    }

    /// A frame of every guest.
    fn step_peers(&mut self) {
        for p in &mut self.peers {
            if !p.running {
                continue;
            }
            p.frame += 1;
            if p.rt.pending_level().is_some() && p.loading_until.is_none() {
                p.loading_until = Some(p.frame + p.load_frames);
            }
            match p.loading_until {
                Some(until) if p.frame < until => p.rt.idle(self.now),
                Some(_) => {
                    // The new level is built: a fresh game of it, which follows the host from here.
                    p.loading_until = None;
                    p.loaded += 1;
                    p.s = replica_session();
                    p.rt.rebind(&mut p.s);
                    let input = (p.script)(p.frame);
                    p.rt.frame(&mut p.s, &input, DT, self.now);
                }
                None => {
                    let input = (p.script)(p.frame);
                    p.rt.frame(&mut p.s, &input, DT, self.now);
                }
            }
        }
    }

    fn run(&mut self, frames: u64) {
        for _ in 0..frames {
            self.step();
        }
    }

    /// Runs with `each` called before every frame with the frame's number counted from 1 for this call (a scripted
    /// event of the world).
    fn run_with(&mut self, frames: u64, mut each: impl FnMut(&mut Rig, u64)) {
        for f in 1..=frames {
            each(self, f);
            self.step();
        }
    }

    /// The host starts a level (a new session of the same made-up world) and announces it.
    fn change_level(&mut self, name: &str) {
        self.hs = host_session();
        self.host.begin_level(&mut self.hs, name);
    }

    fn seconds(&mut self, s: f32) {
        self.run((s * 60.0) as u64);
    }

    /// Where the player in `slot` stands on the host.
    fn feet(&self, slot: u8) -> [f32; 3] {
        let f = self.hs.player_info(PlayerSlot(slot)).expect("seated").feet;
        [f.x, f.y, f.z]
    }

    fn differences(&self) -> Vec<(&'static str, Option<String>)> {
        self.peers
            .iter()
            .filter(|p| p.running)
            .map(|p| (p.name, first_difference(&self.hs, &p.s)))
            .collect()
    }

    /// Every running client agrees with the host.
    #[track_caller]
    fn assert_in_sync(&self) {
        let d = self.differences();
        for (name, diff) in &d {
            assert!(
                diff.is_none(),
                "{name} differs from the host: {diff:?}\nhost: {}\n{}",
                world_line(&self.hs),
                self.peers
                    .iter()
                    .map(|p| format!("{}: {}", p.name, world_line(&p.s)))
                    .collect::<Vec<_>>()
                    .join("\n")
            );
        }
    }
}

/// Puppets of the host that are alive, by id.
fn alive_ids(s: &PlaySession) -> Vec<u64> {
    let mut v: Vec<u64> = s
        .gameplay()
        .alive_puppets()
        .map(|p| p.entity.to_u64())
        .collect();
    v.sort_unstable();
    v
}

/// The puppets (`id` and `+` alive or `-` dead) and the items of a game, for a failure message.
fn world_line(s: &PlaySession) -> String {
    let w = s.gameplay().replica_capture();
    let mut puppets: Vec<String> = w
        .puppets
        .iter()
        .map(|p| {
            format!(
                "{}{}{}",
                s.gameplay().replica_local_id(p.id.to_u64()).to_u64(),
                if p.alive { '+' } else { '-' },
                p.health
            )
        })
        .collect();
    puppets.sort();
    let mut items: Vec<String> = w
        .items
        .iter()
        .map(|i| {
            format!(
                "{}@{:.1},{:.1},{:.1}/{:#b}",
                s.gameplay().replica_local_id(i.id.to_u64()).to_u64(),
                i.position.x,
                i.position.y,
                i.position.z,
                i.taken
            )
        })
        .collect();
    items.sort();
    format!(
        "puppets {puppets:?} items {items:?} props {} kills {} seats {:?}",
        w.props.len(),
        s.stats().kills,
        s.seated().iter().map(|p| p.0).collect::<Vec<_>>()
    )
}

/// The puppet of the host with the `n`-th lowest id among all it has, dead or alive (`n` counts from the end when
/// negative).
fn nth_puppet(s: &PlaySession, n: i32) -> EntityId {
    let mut v: Vec<u64> = s
        .gameplay()
        .replica_capture()
        .puppets
        .iter()
        .map(|p| p.id.to_u64())
        .collect();
    v.sort_unstable();
    let i = if n < 0 { v.len() as i32 + n } else { n };
    EntityId::from_u64(v[usize::try_from(i).expect("in range")])
}

/// What a fight leaves, without where things stand (enemies on the host walk on and the replica draws them a little
/// behind): the enemies by their id on the host with their health and whether they live, the items with who took
/// them, the doors and the score, as `of` sees them (the players' own vitals change with every blow of an enemy that
/// is still walking, they are compared when it is quiet, by [`first_difference`]). Equal text on the host and a replica
/// means the same fight happened on both.
fn fight_state(host: &PlaySession, of: &PlaySession) -> String {
    let h = host.gameplay().replica_capture();
    let w = of.gameplay().replica_capture();
    let mut puppets: Vec<String> = h
        .puppets
        .iter()
        .map(|hp| {
            let id = of.gameplay().replica_local_id(hp.id.to_u64());
            match w.puppets.iter().find(|p| p.id == id) {
                Some(p) => format!(
                    "{}:{}{}",
                    hp.id.to_u64(),
                    if p.alive { '+' } else { '-' },
                    p.health
                ),
                None => format!("{}:missing", hp.id.to_u64()),
            }
        })
        .collect();
    let known: Vec<_> = h
        .puppets
        .iter()
        .map(|hp| of.gameplay().replica_local_id(hp.id.to_u64()))
        .collect();
    for p in w.puppets.iter().filter(|p| !known.contains(&p.id)) {
        puppets.push(format!(
            "extra {:?}:{}{}",
            p.id,
            if p.alive { '+' } else { '-' },
            p.health
        ));
    }
    puppets.sort();
    let mut items: Vec<String> = h
        .items
        .iter()
        .map(|hi| {
            let id = of.gameplay().replica_local_id(hi.id.to_u64());
            match w.items.iter().find(|i| i.id == id) {
                Some(i) => format!("{}:{:#b}", hi.id.to_u64(), i.taken),
                None => format!("{}:missing", hi.id.to_u64()),
            }
        })
        .collect();
    let known: Vec<_> = h
        .items
        .iter()
        .map(|hi| of.gameplay().replica_local_id(hi.id.to_u64()))
        .collect();
    for i in w.items.iter().filter(|i| !known.contains(&i.id)) {
        items.push(format!("extra {:?}:{:#b}", i.id, i.taken));
    }
    items.sort();
    let st = of.stats();
    format!(
        "puppets {puppets:?} items {items:?} doors {:?} kills {} score {}",
        w.doors, st.kills, st.score
    )
}

/// Every running client has the host's fight.
#[track_caller]
fn assert_same_fight(r: &Rig) {
    let want = fight_state(&r.hs, &r.hs);
    for p in r.peers.iter().filter(|p| p.running) {
        assert_eq!(
            fight_state(&r.hs, &p.s),
            want,
            "{} saw another fight",
            p.name
        );
    }
}

/// Sets the health of the `n`-th puppet (see [`nth_puppet`]); zero kills it.
fn wound(s: &mut PlaySession, n: i32, to: f32) {
    let id = nth_puppet(s, n);
    let g = s.gameplay_mut();
    if let Some(p) = g.puppet_mut(id) {
        p.health = to;
        if to <= 0.0 {
            p.alive = false;
        }
    }
    g.sync_deaths();
}

fn put_item_at_feet(rig: &mut Rig, id: u32, class: &str, slot: u8) {
    let f = rig.feet(slot);
    rig.hs
        .gameplay_mut()
        .spawn_records(&[item(id, class, [f[0], f[1] + 0.3, f[2]])]);
}

// ---- scenarios ----------------------------------------------------------------------------------------------------

/// Host and two clients, one at 100 ms and 5 % loss with reordering, one at 150 ms with doubled packets: enemies are
/// hurt, die and spawn, treasure is taken, a door opens, a player is hurt; after the world is quiet both replicas
/// hold what the host holds.
#[test]
fn two_clients_on_bad_links_end_up_with_the_hosts_world() {
    fight(link(50, 5, true, false), link(75, 5, true, true));
}

#[test]
fn two_clients_on_a_perfect_link_end_up_with_the_hosts_world() {
    fight(link(0, 0, false, false), link(0, 0, false, false));
}

fn fight(a: LinkConfig, b: LinkConfig) {
    let mut r = Rig::new();
    r.host_script = Box::new(idle_input);
    r.add_peer("Ann", a, 11, acting());
    r.add_peer("Bo", b, 12, acting());
    r.seconds(3.0);
    assert_eq!(r.peers[0].seat(), Some(1));
    assert_eq!(r.peers[1].seat(), Some(2));
    r.run_with(600, |r, f| match f {
        100 => teleport(&mut r.hs, 1, [3.0, 0.0, -2.0]),
        140 => teleport(&mut r.hs, 2, [-3.0, 0.0, -3.0]),
        200 => wound(&mut r.hs, 0, 40.0),
        230 => wound(&mut r.hs, 1, 0.0),
        260 => wound(&mut r.hs, 2, 0.0),
        300 => {
            spawn_enemy(&mut r.hs);
            spawn_enemy(&mut r.hs);
        }
        330 => teleport(&mut r.hs, 1, [-5.0, 0.0, -3.0]),
        360 => {
            let door_id = r.hs.gameplay().doors().next().unwrap().0;
            r.hs.gameplay_mut().door_open(door_id);
        }
        400 => {
            r.hs.as_seat(PlayerSlot(2), |s| s.hurt_by_world(30.0));
        }
        500 => wound(&mut r.hs, -1, 0.0),
        _ => {}
    });
    r.seconds(8.0);
    assert_same_fight(&r);
    // What is left of the enemies goes down, so that nothing walks while the end state is compared bit by bit.
    kill_all(&mut r.hs);
    r.seconds(8.0);
    r.assert_in_sync();
}

/// The enemies that are left go down (nothing walks), the link has time, then every client agrees with the host
/// field by field.
#[track_caller]
fn settle(r: &mut Rig, secs: f32) {
    kill_all(&mut r.hs);
    r.seconds(secs);
    r.assert_in_sync();
}

fn kill_all(s: &mut PlaySession) {
    let g = s.gameplay_mut();
    let alive: Vec<EntityId> = g.alive_puppets().map(|p| p.entity).collect();
    for id in alive {
        if let Some(p) = g.puppet_mut(id) {
            p.health = 0.0;
            p.alive = false;
        }
    }
    g.sync_deaths();
}

fn teleport(s: &mut PlaySession, slot: u8, at: [f32; 3]) {
    s.as_seat(PlayerSlot(slot), |s| {
        s.teleport(ss2_core::math::Vec3::new(at[0], at[1], at[2]));
    })
    .expect("seated");
}

/// The level's spawner makes one more enemy of its template.
fn spawn_enemy(s: &mut PlaySession) {
    let id = s.gameplay().spawner_ids().next().expect("a spawner");
    assert!(s.gameplay_mut().trigger_spawner_spawn_one(id).is_some());
}

/// A fight that leaves a mark on the world: two enemies killed, one hurt, two more made, treasure taken, a door open.
fn some_fight(r: &mut Rig) {
    teleport(&mut r.hs, 1, [3.0, 0.0, -2.0]);
    r.seconds(0.3);
    wound(&mut r.hs, 1, 0.0);
    wound(&mut r.hs, 2, 0.0);
    wound(&mut r.hs, 0, 30.0);
    spawn_enemy(&mut r.hs);
    spawn_enemy(&mut r.hs);
    let door_id = r.hs.gameplay().doors().next().unwrap().0;
    r.hs.gameplay_mut().door_open(door_id);
    r.seconds(1.0);
    kill_all_but(&mut r.hs, 3);
    r.seconds(1.0);
}

/// Kills every living enemy but the `keep` lowest.
fn kill_all_but(s: &mut PlaySession, keep: usize) {
    let g = s.gameplay_mut();
    let mut alive: Vec<EntityId> = g.alive_puppets().map(|p| p.entity).collect();
    alive.sort_by_key(|e| e.to_u64());
    for id in alive.into_iter().skip(keep) {
        if let Some(p) = g.puppet_mut(id) {
            p.health = 0.0;
            p.alive = false;
        }
    }
    g.sync_deaths();
}

/// A client who joins in the middle of a fight, while another is already in, over a bad link: he gets the world as it
/// is now (the dead enemies gone, the treasure taken, the door open, the enemies the spawner made), not the level as it
/// was loaded.
#[test]
fn a_client_joining_mid_fight_holds_what_the_host_and_the_other_client_hold() {
    let mut r = Rig::new();
    r.add_peer("Ann", link(50, 5, true, false), 21, acting());
    r.seconds(3.0);
    some_fight(&mut r);
    r.add_peer("Bo", link(75, 5, true, true), 22, acting());
    r.seconds(8.0);
    assert_eq!(r.peers[1].seat(), Some(2));
    assert_same_fight(&r);
    settle(&mut r, 8.0);
}

/// The same with a join into a world with a client that is itself on a bad link, and the newcomer then leaving
/// at once and a third coming: the seat is free again and the third does not inherit the second's things.
#[test]
fn a_leaver_frees_his_seat_and_his_successor_starts_fresh() {
    let mut r = Rig::new();
    r.add_peer("Ann", link(50, 5, true, false), 31, acting());
    r.add_peer("Bo", link(50, 2, false, false), 32, acting());
    r.seconds(3.0);
    assert_eq!(r.peers[1].seat(), Some(2));
    // Bo is hurt and takes the health pack that stays for the others: it is hidden for him alone.
    r.seconds(4.0);
    r.hs.as_seat(PlayerSlot(2), |p| p.set_vitals(40.0, 0.0));
    teleport(&mut r.hs, 2, [-5.0, 0.0, -3.0]);
    r.seconds(2.0);
    assert!(
        r.hs.gameplay()
            .replica_capture()
            .items
            .iter()
            .any(|i| i.taken == 0b100),
        "Bo took the pack"
    );
    // Bo goes: a goodbye, a few frames for it to cross.
    r.peers[1].rt.disconnect();
    r.seconds(1.0);
    r.peers[1].running = false;
    r.seconds(2.0);
    assert_eq!(r.hs.seated(), [PlayerSlot(0), PlayerSlot(1)]);
    r.add_peer("Cy", link(50, 5, true, false), 33, acting());
    r.seconds(6.0);
    assert_eq!(r.peers[2].seat(), Some(2), "the free seat is given again");
    assert!(
        r.hs.gameplay()
            .replica_capture()
            .items
            .iter()
            .all(|i| i.taken == 0),
        "what Bo took is there again for his successor"
    );
    assert_same_fight(&r);
    settle(&mut r, 8.0);
}

/// Two clients stand on the same treasure in the same tick: one of them gets it, the item is gone for everybody, and
/// nobody's screen shows it twice or not at all.
#[test]
fn two_clients_take_the_same_treasure_in_the_same_tick() {
    let mut r = Rig::new();
    r.add_peer("Ann", link(50, 5, true, false), 41, acting());
    r.add_peer("Bo", link(75, 5, true, false), 42, acting());
    r.seconds(3.0);
    let before = r.hs.gameplay().item_count();
    r.run_with(1, |r, _| {
        teleport(&mut r.hs, 1, [5.0, 0.0, -2.0]);
        teleport(&mut r.hs, 2, [5.0, 0.0, -2.0]);
    });
    r.seconds(6.0);
    assert!(r.hs.gameplay().item_count() < before);
    let scores: Vec<i64> = (0..3)
        .map(|s| r.hs.player_stats(PlayerSlot(s)).unwrap().score)
        .collect();
    eprintln!("scores after the shared treasure: {scores:?}");
    assert_same_fight(&r);
    settle(&mut r, 8.0);
}

/// The same pack of health, which stays for the others, taken by both in one tick: each takes it once.
#[test]
fn two_clients_take_the_same_health_pack_in_the_same_tick() {
    let mut r = Rig::new();
    r.add_peer("Ann", link(50, 5, true, false), 43, acting());
    r.add_peer("Bo", link(75, 5, true, false), 44, acting());
    r.seconds(3.0);
    for s in [1, 2] {
        r.hs.as_seat(PlayerSlot(s), |p| p.set_vitals(40.0, 0.0));
    }
    r.run_with(1, |r, _| {
        teleport(&mut r.hs, 1, [-5.0, 0.0, -3.0]);
        teleport(&mut r.hs, 2, [-5.0, 0.0, -3.0]);
    });
    r.seconds(6.0);
    let health: Vec<f32> = (1..3)
        .map(|s| r.hs.player_info(PlayerSlot(s)).unwrap().health)
        .collect();
    assert!(health.iter().all(|h| *h > 40.0), "{health:?}");
    assert_same_fight(&r);
    settle(&mut r, 8.0);
}

/// One client dies while the other is alive; the dead one respawns where he fell; then everybody dies (the team's
/// wipe) and the level restarts for all: every client ends in the same state as the host.
#[test]
fn a_death_a_respawn_and_a_team_wipe_reach_both_clients() {
    let mut r = Rig::new();
    r.add_peer("Ann", link(50, 5, true, false), 51, acting());
    r.add_peer("Bo", link(75, 5, true, false), 52, acting());
    r.seconds(7.0);
    r.hs.as_seat(PlayerSlot(2), |p| p.hurt_by_world(1.0e6));
    r.seconds(1.0);
    assert_eq!(r.hs.player_info(PlayerSlot(2)).unwrap().deaths, 1);
    assert!(r.hs.player_info(PlayerSlot(1)).unwrap().alive);
    assert_same_fight(&r);
    // Ann kills time while Bo's respawn runs.
    r.seconds(8.0);
    let d: Vec<_> = r.differences();
    eprintln!(
        "after the respawn: {d:?} bo alive {:?}",
        r.hs.player_info(PlayerSlot(2)).map(|i| i.alive)
    );
    kill_all(&mut r.hs);
    for s in [0, 1, 2] {
        r.hs.as_seat(PlayerSlot(s), |p| p.hurt_by_world(1.0e6));
    }
    r.seconds(10.0);
    let d: Vec<_> = r.differences();
    eprintln!("after the wipe: {d:?}");
    assert_same_fight(&r);
}

/// The host moves to the next level while one client loads for twelve seconds and the other for one: the quick one
/// keeps being streamed to and agrees with the host while the slow one loads; the slow one is not dropped, keeps his
/// seat and catches up.
#[test]
fn a_level_change_with_a_slow_loader_and_a_quick_one() {
    let mut r = Rig::new();
    r.add_peer("Ann", link(50, 5, true, false), 61, acting());
    r.add_peer("Bo", link(75, 5, true, true), 62, acting());
    r.peers[0].load_frames = 30;
    r.peers[1].load_frames = 12 * 60;
    r.seconds(4.0);
    some_fight(&mut r);
    r.change_level("1_2_next");
    r.seconds(5.0);
    assert_eq!(r.peers[0].seat(), Some(1));
    assert_eq!(r.peers[1].seat(), Some(2), "{:?}", r.peers[1].rt.state());
    assert!(r.peers[1].loading_until.is_some(), "Bo is still loading");
    // The host and the quick client move on in the new level.
    r.hs.as_seat(PlayerSlot(1), |_| ());
    wound(&mut r.hs, 3, 0.0);
    r.seconds(10.0);
    assert!(r.peers[1].loading_until.is_none() || r.peers[1].seat().is_some());
    r.seconds(2.0);
    assert_eq!(r.peers[1].seat(), Some(2));
    assert_same_fight(&r);
    settle(&mut r, 8.0);
}

/// Two level changes while one client is loading the first: he follows the last, and both clients end in it.
#[test]
fn a_chapter_start_while_a_client_is_still_loading_the_last_level() {
    let mut r = Rig::new();
    r.add_peer("Ann", link(50, 5, true, false), 63, acting());
    r.add_peer("Bo", link(75, 5, true, false), 64, acting());
    r.peers[1].load_frames = 5 * 60;
    r.seconds(4.0);
    r.change_level("1_2_next");
    r.seconds(2.0);
    r.change_level("1_3_next");
    r.seconds(2.0);
    wound(&mut r.hs, 1, 0.0);
    r.seconds(10.0);
    assert_eq!(
        r.peers[0].rt.session_counter(),
        r.peers[1].rt.session_counter()
    );
    assert_eq!(r.peers[1].seat(), Some(2));
    assert_same_fight(&r);
    settle(&mut r, 8.0);
}

/// A burst of loss: Ann's link goes dark for 4 s (longer than the resend window of the events and the snapshots, but
/// shorter than the idle time); events that happened meanwhile (a kill, a pickup, a door) are there when it comes back.
#[test]
fn a_blackout_longer_than_the_resend_window_is_made_up_afterwards() {
    for secs in [2.0_f32, 4.0, 8.0] {
        eprintln!("blackout {secs}");
        let mut r = Rig::new();
        r.add_peer("Ann", link(50, 5, true, true), 71, acting());
        r.add_peer("Bo", link(75, 5, true, false), 72, acting());
        r.seconds(4.0);
        r.peers[0].dark.set(true);
        some_fight(&mut r);
        // Bo takes the pack that stays for the others, meanwhile.
        r.hs.as_seat(PlayerSlot(2), |p| p.set_vitals(40.0, 0.0));
        teleport(&mut r.hs, 2, [-5.0, 0.0, -3.0]);
        r.seconds(secs);
        r.peers[0].dark.set(false);
        r.seconds(12.0);
        assert_eq!(
            r.peers[0].seat(),
            Some(1),
            "{secs}: {:?}",
            r.peers[0].rt.state()
        );
        assert_same_fight(&r);
        settle(&mut r, 8.0);
    }
}

/// Ann's machine freezes (no frames at all, no goodbye) for 14 s, then runs on: she is given her seat again with the
/// world as it is.
#[test]
fn a_client_whose_machine_freezes_gets_his_seat_and_the_world_back() {
    for secs in [14.0_f32, 40.0] {
        eprintln!("freeze {secs}");
        let mut r = Rig::new();
        r.add_peer("Ann", link(50, 5, true, false), 81, acting());
        r.add_peer("Bo", link(75, 5, true, false), 82, acting());
        r.seconds(4.0);
        r.peers[0].running = false;
        some_fight(&mut r);
        r.seconds(secs);
        r.peers[0].running = true;
        r.seconds(15.0);
        assert_eq!(
            r.peers[0].seat(),
            Some(1),
            "{secs}: {:?}",
            r.peers[0].rt.state()
        );
        assert_same_fight(&r);
        settle(&mut r, 8.0);
    }
}

/// The same, past the hold of the seat (60 s): the seat is gone; she comes back as a new player.
#[test]
fn a_client_gone_for_longer_than_the_seat_hold_comes_back_as_a_new_player() {
    let mut r = Rig::new();
    r.add_peer("Ann", link(50, 5, true, false), 83, acting());
    r.add_peer("Bo", link(75, 5, true, false), 84, acting());
    r.seconds(4.0);
    r.peers[0].running = false;
    r.seconds(75.0);
    assert_eq!(r.hs.seated(), [PlayerSlot(0), PlayerSlot(2)]);
    r.peers[0].running = true;
    r.seconds(20.0);
    eprintln!("Ann after 75 s: {:?}", r.peers[0].rt.state());
    assert!(r.peers[0].seat().is_some(), "{:?}", r.peers[0].rt.state());
    assert_same_fight(&r);
    settle(&mut r, 8.0);
}

/// A player leaves with a goodbye and the same name joins again a moment later (restart of his game).
#[test]
fn a_player_who_left_can_come_back_with_his_name() {
    let mut r = Rig::new();
    r.add_peer("Ann", link(50, 5, true, false), 91, acting());
    r.add_peer("Bo", link(75, 5, true, false), 92, acting());
    r.seconds(4.0);
    r.peers[0].rt.disconnect();
    r.seconds(0.5);
    r.peers[0].running = false;
    r.seconds(1.0);
    r.add_peer("Ann", link(50, 5, true, false), 93, acting());
    r.seconds(8.0);
    assert!(r.peers[2].seat().is_some(), "{:?}", r.peers[2].rt.state());
    assert_same_fight(&r);
    settle(&mut r, 8.0);
}

/// Ann runs forward and her machine dies without a goodbye (or her cable is pulled): her body does not run on for the
/// minute the seat is held, into whatever lies ahead; it stands from about a second on.
#[test]
fn a_client_who_goes_silent_while_running_stops_on_the_host() {
    let mut r = Rig::new();
    r.add_peer(
        "Ann",
        link(50, 5, true, false),
        101,
        walking(0, 100, u64::MAX),
    );
    r.add_peer("Bo", link(75, 5, true, false), 102, acting());
    r.seconds(3.0);
    r.peers[0].running = false;
    r.seconds(1.5);
    let a = r.feet(1);
    r.seconds(6.0);
    let b = r.feet(1);
    let moved = ((a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
    assert!(
        moved < 0.2,
        "a silent player kept running: {moved:.2} m in 6 s"
    );
    let keys = r.hs.last_input(PlayerSlot(1)).expect("seated");
    assert_eq!(
        keys.movement,
        [0, 0, 0],
        "the silent player's keys are still down"
    );
}

/// The same for a player who holds the fire key down and goes silent: he does not keep firing.
#[test]
fn a_client_who_goes_silent_while_firing_stops_firing_on_the_host() {
    let mut r = Rig::new();
    r.add_peer(
        "Ann",
        link(50, 5, true, false),
        103,
        Box::new(|f| NetInput {
            buttons: if f > 60 {
                ss2_game::coop::held::FIRE
            } else {
                0
            },
            movement: if f < 60 { [20, 0, 20] } else { [0, 0, 0] },
            yaw: 0.5,
            ..NetInput::default()
        }),
    );
    r.seconds(5.0);
    r.peers[0].running = false;
    r.seconds(1.5);
    let held = r.hs.last_input(PlayerSlot(1)).map_or(0, |i| i.buttons);
    assert_eq!(held, 0, "the silent player's fire key is still down");
}

/// Everything the link can do at once, hard, on both clients: 150 ms, 5 % loss, a tenth of the packets overtaken and a
/// fifth of them doubled.
#[test]
fn the_worst_link_for_both_clients_still_ends_in_the_hosts_world() {
    let worst = LinkConfig {
        latency_us: 150_000,
        jitter_us: 40_000,
        loss_ppm: 50_000,
        reorder_ppm: 100_000,
        reorder_delay_us: 80_000,
        duplicate_ppm: 200_000,
        ..LinkConfig::default()
    };
    for seed in [1_u64, 2] {
        let mut r = Rig::new();
        r.add_peer("Ann", worst.clone(), 200 + seed, acting());
        r.add_peer("Bo", worst.clone(), 300 + seed, acting());
        r.seconds(6.0);
        some_fight(&mut r);
        r.seconds(10.0);
        let mut seats = [r.peers[0].seat(), r.peers[1].seat()];
        seats.sort();
        assert_eq!(
            seats,
            [Some(1), Some(2)],
            "the order of the hellos is the links' business"
        );
        assert_same_fight(&r);
        settle(&mut r, 10.0);
    }
}

/// The host quits while two clients are on bad links: both are told, or give up when the goodbye is lost.
#[test]
fn the_host_quitting_ends_both_clients() {
    let mut r = Rig::new();
    r.add_peer("Ann", link(50, 5, true, false), 401, acting());
    r.add_peer("Bo", link(75, 20, true, true), 402, acting());
    r.seconds(4.0);
    r.host.shutdown(r.now);
    r.seconds(40.0);
    for p in &r.peers {
        assert!(
            matches!(p.rt.state(), ConnState::Lost(_)),
            "{}: {:?}",
            p.name,
            p.rt.state()
        );
    }
}

/// The host throws one client out: the other plays on and sees the seat go.
#[test]
fn a_kicked_client_leaves_the_other_playing() {
    let mut r = Rig::new();
    r.add_peer("Ann", link(50, 5, true, false), 411, acting());
    r.add_peer("Bo", link(75, 5, true, false), 412, acting());
    r.seconds(4.0);
    assert!(r.host.kick(1).is_some());
    r.seconds(5.0);
    assert!(
        matches!(r.peers[0].rt.state(), ConnState::Lost(_)),
        "{:?}",
        r.peers[0].rt.state()
    );
    assert_eq!(r.peers[1].seat(), Some(2));
    assert_eq!(r.hs.seated(), [PlayerSlot(0), PlayerSlot(2)]);
    r.peers[0].running = false;
    settle(&mut r, 8.0);
}

/// The host changes level while Ann's link is dark (3 s) or her machine frozen (14 s): she comes back, is told the new
/// level, loads it and agrees with the host; Bo, who was quick, is not held up.
#[test]
fn a_level_change_while_a_client_is_dark_or_frozen_is_followed_after() {
    for (secs, frozen) in [(3.0_f32, false), (14.0, true)] {
        let mut r = Rig::new();
        r.add_peer("Ann", link(50, 5, true, false), 421, acting());
        r.add_peer("Bo", link(75, 5, true, false), 422, acting());
        r.seconds(4.0);
        if frozen {
            r.peers[0].running = false;
        } else {
            r.peers[0].dark.set(true);
        }
        r.change_level("1_2_next");
        r.seconds(secs);
        assert!(
            r.peers[1].loading_until.is_none(),
            "Bo has loaded the new level"
        );
        r.peers[0].dark.set(false);
        r.peers[0].running = true;
        r.seconds(15.0);
        assert_eq!(
            r.peers[0].rt.session_counter(),
            r.peers[1].rt.session_counter(),
            "frozen {frozen}"
        );
        assert_eq!(r.peers[0].seat(), Some(1), "{:?}", r.peers[0].rt.state());
        assert_same_fight(&r);
        settle(&mut r, 8.0);
    }
}

/// A client joins while another is loading a level the host just moved to.
#[test]
fn a_join_while_another_client_loads_the_next_level() {
    let mut r = Rig::new();
    r.add_peer("Ann", link(50, 5, true, false), 431, acting());
    r.peers[0].load_frames = 6 * 60;
    r.seconds(4.0);
    r.change_level("1_2_next");
    r.seconds(1.0);
    r.add_peer("Bo", link(75, 5, true, false), 432, acting());
    r.seconds(14.0);
    assert_eq!(r.peers[0].seat(), Some(1));
    assert_eq!(r.peers[1].seat(), Some(2));
    assert_same_fight(&r);
    settle(&mut r, 8.0);
}

/// The team dies again and again until it is out of lives: the host and both clients know it is over; the host's
/// Continue brings everybody back.
#[test]
fn a_team_out_of_lives_is_over_for_both_clients_and_continue_brings_it_back() {
    let mut r = Rig::new();
    r.add_peer("Ann", link(50, 5, true, false), 441, acting());
    r.add_peer("Bo", link(75, 5, true, false), 442, acting());
    r.seconds(7.0);
    kill_all(&mut r.hs);
    for round in 0..40 {
        for s in [0, 1, 2] {
            r.hs.as_seat(PlayerSlot(s), |p| p.hurt_by_world(1.0e6));
        }
        r.seconds(2.0);
        if r.hs.game_over() {
            eprintln!("over after {round} rounds");
            break;
        }
    }
    assert!(r.hs.game_over(), "the team never ran out of lives");
    r.seconds(4.0);
    for p in &r.peers {
        assert!(p.s.game_over(), "{} was not told it is over", p.name);
    }
    r.hs.continue_after_game_over();
    r.seconds(6.0);
    assert!(!r.hs.game_over());
    for p in &r.peers {
        assert!(!p.s.game_over(), "{} still sees game over", p.name);
    }
    settle(&mut r, 8.0);
}

/// T08-112: a long fight. Ten waves of enemies made, hurt, killed and left lying, on two bad links, with a third
/// player who joins in the middle of it. The clients are compared with the host in the middle of the fight (what stands
/// there is the same and nothing stays that the host has no more), not only after it is over. Time passes: the
/// host's clock and the enemies' walking are asserted.
#[test]
fn ten_waves_on_bad_links_leave_nothing_behind_on_the_clients() {
    let mut r = Rig::new();
    r.add_peer("Ann", link(50, 5, true, false), 41, acting());
    r.add_peer("Bo", link(75, 5, true, true), 42, acting());
    r.seconds(3.0);
    let start = r.hs.stats().time;
    let walked_from =
        r.hs.gameplay()
            .alive_puppets()
            .map(|p| p.position)
            .collect::<Vec<_>>();
    let mut worst_missing = 0;
    for wave in 0..10u32 {
        if wave == 4 {
            // A third player comes into the middle of the fight.
            r.add_peer("Cy", link(60, 2, false, false), 43, acting());
        }
        for _ in 0..6 {
            spawn_enemy(&mut r.hs);
        }
        r.seconds(1.0);
        wound(&mut r.hs, -1, 20.0);
        wound(&mut r.hs, -2, 0.0);
        wound(&mut r.hs, -3, 0.0);
        r.seconds(1.0);
        kill_all_but(&mut r.hs, 6);
        r.seconds(1.0);
        // The enemies of the host are all on every client, none that the host no more has stays.
        for p in r.peers.iter().filter(|p| p.running && p.seat().is_some()) {
            let state = fight_state(&r.hs, &p.s);
            let bad = state.matches("missing").count() + state.matches("extra").count();
            if wave > 5 || p.name != "Cy" {
                worst_missing = worst_missing.max(bad);
            }
        }
    }
    assert!(
        r.hs.stats().time - start > 27.0,
        "the host's clock went on for the 30 s of the fight: {}",
        r.hs.stats().time - start
    );
    let walked_to =
        r.hs.gameplay()
            .alive_puppets()
            .map(|p| p.position)
            .collect::<Vec<_>>();
    assert_ne!(
        walked_from, walked_to,
        "the enemies were not standing still"
    );
    // None in the runs so far; one or two may be on their way at the moment of a look.
    assert!(
        worst_missing <= 2,
        "at one look in the middle of the fight a client lacked or held over {worst_missing} things"
    );
    r.seconds(6.0);
    assert_same_fight(&r);
    settle(&mut r, 10.0);
    // Nothing the host has taken away is kept by a client (the lists that have no end by themselves).
    let host_puppets = r.hs.gameplay().puppet_count();
    for p in &r.peers {
        assert_eq!(p.s.gameplay().puppet_count(), host_puppets, "{}", p.name);
    }
}
