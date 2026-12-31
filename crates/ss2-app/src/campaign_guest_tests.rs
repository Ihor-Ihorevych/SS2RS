//! Whether the second player of a co-op game sees and meets the same world as the host, in every level (roadmap
//! T08-116). A level is played by the app as a hosted game (a [`CoopApp`] over the in-memory link, on a clock the tool
//! keeps), the host's own player is led from one thing the scripts wait for to the next as `campaign_arrive_tests`
//! does it, and a guest, a second [`PlaySession`] of the level that follows the host through the real client loop, is
//! compared with the host every half second: thing by thing, by its own identity. What stays different for some
//! seconds is told, with what it was on each side. A second guest joins in the middle of each chapter and is compared
//! the same way. The guest can be the one who does what the scripts wait for. It judges nothing and fails only on a
//! panic. How to start it: `docs/SCENARIOS.md`. Needs the game data; what it prints is game content and stays out
//! of the repository.

use super::*;
use crate::coop_app::CoopApp;
use crate::coop_net::{AppClock, NetClientLink, client_over};
use crate::coop_runtime::{ClientRuntime, ConnState};
use ss2_game::coop::{NetInput, PlayerSlot};
use ss2_game::difficulty::Difficulty;
use ss2_game::entities::GameplayWorld;
use ss2_game::projectile::{DamageHit, DamageTarget, DamageType};
use ss2_game::triggers::GameEvent;
use ss2_net::netsim::LinkConfig;
use ss2_net::session::PeerId;
use ss2_physics::query::DynamicCollider;
use ss2_transport::{Impaired, LoopbackNet, LoopbackTransport, Transport};
use ss2_world::nav::NavGraph;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// One frame of play, microseconds.
const FRAME_US: u64 = 16_667;
/// One frame of play, seconds.
const STEP: f32 = 1.0 / 60.0;
/// Frames between two looks at the two worlds.
const EVERY: u64 = 30;
/// Seconds a difference must last to be told.
const PERSIST: f32 = 3.0;
/// A new chapter whose place is farther than this from the player begins there, metres.
const ELSEWHERE: f32 = 60.0;
/// How far from the guest a thing counts as near him, metres.
const NEAR: f32 = 30.0;
/// A thing that moves more than this in one frame has jumped, metres.
const JUMP: f32 = 1.0;
/// The seat of the guest.
const GUEST: PlayerSlot = PlayerSlot(1);

type Link = Bursty<Impaired<LoopbackTransport>>;

#[path = "boss_duo_tests.rs"]
mod duo;

#[path = "campaign_lift_duo_tests.rs"]
mod lift_duo;

#[path = "reckless_coop_tests.rs"]
pub(in crate::app::campaign_tests) mod reckless_coop;

/// What can be asked of the tool from outside.
struct Asks {
    /// The link of the guests.
    link: LinkConfig,
    /// T08-122: the link loses its packets in bursts too (`SS2_GUEST_LINK=phone`).
    bursts: bool,
    /// The guest, not the host, does what the scripts wait for.
    guest_does: bool,
    /// Seconds of play for one start.
    most: f32,
    /// A second guest joins this many seconds after each chapter began; 0: none.
    late: f32,
    /// The guest dies once, this many seconds into the run; 0: not.
    dies: f32,
    /// Everything told, not only what lasted.
    all: bool,
    /// Seconds an enemy lives before the tool takes it away, so that the scripts go on.
    lives: f32,
    /// T08-119: how many guests are there from the start (seats 1 to this number).
    pack: usize,
    /// T08-119: the guest dies at `dies` and so do all the other guests.
    dies_all: bool,
    /// T08-119: only the last guest of the pack ("Cy" of three) has `link`, the others have a clean one.
    bad_last: bool,
}

/// The names of the guests of a pack.
const PACK: [&str; 7] = ["Ann", "Bob", "Cy", "Dee", "Eve", "Fay", "Gus"];

/// T08-122: packets lost in bursts, in both directions: a link is *good* or *bad* and moves from one to the other by a
/// chance at every packet; every packet of a bad stretch is lost. 1.05 % to go bad and 20 % to come back make a stretch of
/// five packets on average and 5 % of all packets lost.
pub(super) struct Bursty<T: Transport> {
    inner: T,
    /// What this node sends, what it receives.
    out: Gilbert,
    inn: Gilbert,
    on: bool,
}

/// One direction of [`Bursty`].
struct Gilbert {
    rng: u64,
    bad: bool,
}

impl Gilbert {
    fn new(seed: u64) -> Self {
        Self {
            rng: seed ^ 0x9E37_79B9_7F4A_7C15,
            bad: false,
        }
    }

    /// Whether the next packet is lost.
    fn lost(&mut self) -> bool {
        // SplitMix64.
        self.rng = self.rng.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.rng;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        let chance = (z ^ (z >> 31)) % 1_000_000;
        self.bad = if self.bad {
            chance >= 200_000
        } else {
            chance < 10_500
        };
        self.bad
    }
}

impl<T: Transport> Bursty<T> {
    pub(super) fn new(inner: T, on: bool, seed: u64) -> Self {
        Self {
            inner,
            out: Gilbert::new(seed),
            inn: Gilbert::new(seed ^ 0xD1B5_4A32_D192_ED03),
            on,
        }
    }
}

impl<T: Transport> Transport for Bursty<T> {
    fn send(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), ss2_transport::TransportError> {
        if self.on && self.out.lost() {
            return Ok(());
        }
        self.inner.send(to, bytes)
    }

    fn recv(&mut self) -> Option<(PeerId, Vec<u8>)> {
        loop {
            let got = self.inner.recv()?;
            if self.on && self.inn.lost() {
                continue;
            }
            return Some(got);
        }
    }

    fn forget(&mut self, peer: PeerId) {
        self.inner.forget(peer);
    }

    fn advance(&mut self, now_us: u64) {
        self.inner.advance(now_us);
    }
}

/// Whether a link is named one that loses in bursts.
pub(super) fn bursts_by(word: &str) -> bool {
    word == "phone"
}

/// How a link is named. `phone` (T08-122) is a phone's: 150 ms, 60 ms jitter each way, and 5 % loss in bursts
/// ([`Bursty`]).
pub(super) fn link_by(word: &str) -> LinkConfig {
    match word {
        "phone" => LinkConfig {
            latency_us: 150_000,
            jitter_us: 60_000,
            ..LinkConfig::default()
        },
        "bad" => LinkConfig {
            latency_us: 100_000,
            jitter_us: 20_000,
            loss_ppm: 20_000,
            ..LinkConfig::default()
        },
        _ => LinkConfig::default(),
    }
}

/// One thing that differs now.
#[derive(Clone, Debug)]
struct Open {
    first: f32,
    last: f32,
    samples: u32,
    text: String,
}

/// The differences between a host and a guest over time.
#[derive(Default)]
struct Ledger {
    open: BTreeMap<String, Open>,
    /// What lasted and is over.
    over: Vec<(String, Open)>,
    /// How many differences there were in all, by kind, however short, and the longest of them, seconds.
    brief: BTreeMap<String, (u32, f32)>,
    /// One example of each kind of brief difference: the key and what it said.
    example: BTreeMap<String, (String, f32, String)>,
}

impl Ledger {
    /// What a look found at `now`: the old ones that are not found again are over.
    fn note(&mut self, now: f32, found: BTreeMap<String, String>) {
        let gone: Vec<String> = self
            .open
            .keys()
            .filter(|k| !found.contains_key(*k))
            .cloned()
            .collect();
        for key in gone {
            if let Some(open) = self.open.remove(&key) {
                if open.last - open.first >= PERSIST {
                    self.over.push((key, open));
                } else {
                    let b = self.brief.entry(kind_of(&key)).or_default();
                    b.0 += 1;
                    if open.last - open.first >= b.1 {
                        self.example
                            .insert(kind_of(&key), (key.clone(), open.first, open.text.clone()));
                    }
                    b.1 = b.1.max(open.last - open.first);
                }
            }
        }
        for (key, text) in found {
            let open = self.open.entry(key).or_insert_with(|| Open {
                first: now,
                last: now,
                samples: 0,
                text: String::new(),
            });
            open.last = now;
            open.samples += 1;
            open.text = text;
        }
    }
}

/// The first words of a key: what kind of thing it is.
fn kind_of(key: &str) -> String {
    key.split_whitespace().take(2).collect::<Vec<_>>().join(" ")
}

fn file_name(path: Option<&str>) -> String {
    let path = path.unwrap_or("?");
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    file.split('.').next().unwrap_or(file).to_owned()
}

fn level_filter() -> QueryFilter {
    QueryFilter {
        mask: Layers::PLATFORM,
        ..QueryFilter::default()
    }
}

/// The floor under `at`, at most `down` below it.
fn floor_under(world: &ss2_physics::query::QueryWorld, at: Vec3, down: f32) -> Option<Vec3> {
    let ray = Ray::new(at, Vec3::NEG_Y)?;
    let hit = world.raycast(&ray, down, &level_filter())?;
    (hit.normal.y > 0.6).then(|| at - Vec3::Y * (hit.distance - 0.05))
}

/// A level's game as the app makes it for a client.
fn guest_session(levels: &Levels, id: &str) -> PlaySession {
    let level = levels.load(id, &mut |_| {}).expect("the level loads");
    let mut s = crate::play::build_session(
        level.scene,
        level.physics,
        &level.wld_bytes,
        None,
        levels.vfs(),
        id,
        Difficulty::Normal,
    );
    s.set_respawn_on_fire(true);
    s.respawn();
    if let Some(vfs) = levels.vfs() {
        crate::door_render::make_solid(vfs, s.gameplay_mut());
    }
    s
}

/// What a guest saw happen to what is near him.
#[derive(Default)]
struct Moves {
    /// Things that moved more than [`JUMP`] in one frame, by what.
    jumps: u32,
    /// The biggest of them, metres, and which.
    worst: (f32, String),
    /// How many of them the host had moved as much a moment before.
    host_did: u32,
    /// Seconds a puppet near him moved on without a movement animation, by its file.
    slides: BTreeMap<String, f32>,
    /// The biggest step of his own body in one frame, metres.
    own: f32,
    /// Where his own body was a frame ago.
    own_before: Option<Vec3>,
    /// How each puppet was read a frame ago, by his entity ids (T08-123).
    probes: BTreeMap<EntityId, ss2_game::play::coop_predict::RemoteProbe>,
    /// Where each puppet was drawn a frame ago, as the app draws them between snapshots (T08-123).
    drawn_before: BTreeMap<EntityId, Vec3>,
    /// Where the host's player was drawn a frame ago, and where he really stood, with how many frames ago he last moved
    /// over a metre in one frame himself (T08-123).
    host_drawn: Option<Vec3>,
    host_real: Option<Vec3>,
    host_moved_ago: u32,
    /// For the puppets that are stale now: where the host's puppet was when it began and where it is now.
    stale_host: BTreeMap<EntityId, (Vec3, Vec3)>,
    /// Whether each puppet was stale a frame ago.
    stale_seen: BTreeMap<EntityId, bool>,
    /// How far the render clock was behind the one found afresh, at most either way, and the sum of its size over the
    /// frames (T08-123), microseconds, and the frames.
    backlog_max: (i64, i64),
    backlog_sum: (u64, u64),
    /// The ease of each puppet's drawn place, by its host id.
    eases: BTreeMap<u64, ss2_game::play::coop_predict::Ease>,
    /// The jumps of the host's player as drawn, and the biggest, metres.
    player_jumps: u32,
    player_worst: f32,
    /// The jumps of what is drawn, not the host's own: by size (1 to 1.5, 1.5 to 2, 2 to 3, over 3 metres).
    drawn_sizes: [u32; 4],
    /// The jumps of what is drawn by the way the track was read: count, the biggest step, an example (T08-123).
    causes: BTreeMap<String, (u32, f32, String)>,
}

/// A second player: his game and what he met.
struct Guest {
    name: &'static str,
    rt: ClientRuntime<NetClientLink<Link>>,
    s: PlaySession,
    /// When he was made, microseconds.
    born: u64,
    /// When the first snapshot was applied.
    first: Option<u64>,
    /// The ledger of what differed from the host.
    ledger: Ledger,
    /// Where each puppet was a frame ago (his entity ids).
    before: BTreeMap<EntityId, Vec3>,
    moves: Moves,
    /// Lines of script messages heard.
    said: usize,
    /// The most bytes in a second that reached him.
    bytes: u64,
    /// T08-119: the bytes a second that reached him, in kilobytes, every half second.
    rate: Vec<u32>,
    /// How far behind the host he draws the others, the most, microseconds.
    delay: u64,
    /// T08-179: what each of his frames took, wall clock, microseconds, and how many characters he had then.
    cost: Vec<(u32, u32)>,
    /// The seat he was given.
    seat: Option<u8>,
    /// How long his game took to build, wall clock.
    built: std::time::Duration,
    /// Things the host has that he has not yet, by the host's id: when it was first missed, seconds, and what it is.
    waiting: BTreeMap<u64, (f32, String)>,
    /// T08-118: how near either player came to each thing that was missing (metres, by host id).
    closest: BTreeMap<u64, f32>,
    /// T08-118: for each thing that came late: how long and how near a player had been to it meanwhile.
    arrived_near: Vec<(f32, f32)>,
    /// How long things took to come to him once the host had them, seconds, and what they were.
    arrived: Vec<(f32, String)>,
    /// Things the host lost again before they came to him: how long they were missing, and what.
    never_came: Vec<(f32, String)>,
    frames: u64,
    /// The length of the guest's frame, seconds: a sixtieth, but for the reckless player (T12-028).
    dt: f32,
    /// T08-117: what a person at this seat is doing with the mouse and keys, if the tool plays him.
    play: Option<duo::Play>,
    /// T07-100: he jumps once a second.
    hops: bool,
    /// The next level the host's event told him of.
    exit_event: Option<String>,
}

impl Guest {
    fn frame(
        &mut self,
        now: u64,
        host: &PlaySession,
        host_moved: &BTreeMap<EntityId, f32>,
        time: f32,
    ) {
        let mut input = self.play.as_ref().map_or_else(NetInput::default, |p| {
            p.input(
                &self.s,
                PlayerSlot(self.seat.unwrap_or(GUEST.0)),
                self.rt.link().render_time_us(),
            )
        });
        if self.hops && self.frames % 60 < 3 {
            input.buttons |= ss2_game::coop::held::JUMP;
        }
        let began = Instant::now();
        self.rt.frame(&mut self.s, &input, self.dt, now);
        self.cost.push((
            began.elapsed().as_micros() as u32,
            self.s.gameplay().alive_puppets().count() as u32,
        ));
        if let ConnState::Connected(slot) = self.rt.state() {
            self.seat = Some(slot.0);
        }
        if self.first.is_none() {
            let stats = self.rt.link().endpoint().stats();
            if stats.full_snapshots + stats.delta_snapshots > 0 {
                self.first = Some(now);
            }
        }
        // What the app reads and plays: here it is only taken away.
        for event in self.s.take_replica_events() {
            if let ss2_game::play::coop_replication::NetEvent::LevelExit(path) = event {
                self.exit_event = Some(path);
            }
        }
        let g = self.s.gameplay_mut();
        let _ = g.take_world_sounds();
        let _ = g.drain_sound_requests();
        self.said += g.take_script_messages().len();
        self.watch_moves(host, host_moved, time);
        self.frames += 1;
        if self.first.is_some() && self.frames.is_multiple_of(6) {
            self.watch_arrivals(host, time);
        }
        let stats = self.rt.link().endpoint().stats();
        self.bytes = self.bytes.max(stats.bytes_in_per_sec);
        if self.first.is_some() && self.frames.is_multiple_of(30) {
            self.rate.push((stats.bytes_in_per_sec / 1000) as u32);
        }
        self.delay = self.delay.max(stats.interpolation_delay_us);
    }

    /// How long what the host has (enemies, items) takes to come to him.
    fn watch_arrivals(&mut self, host: &PlaySession, time: f32) {
        let hg = host.gameplay();
        let gg = self.s.gameplay();
        let guest_items: BTreeSet<EntityId> = gg.alive_items().map(|i| i.entity).collect();
        let mut here = BTreeSet::new();
        let mut missing: Vec<(u64, String)> = Vec::new();
        for p in hg.alive_puppets().filter(|p| !p.hidden) {
            let h = p.entity.to_u64();
            here.insert(h);
            if gg.puppet(gg.replica_local_id(h)).is_none() {
                missing.push((h, format!("puppet {}", puppet_label(hg, p.entity))));
            }
        }
        for i in hg.alive_items() {
            let h = i.entity.to_u64();
            here.insert(h);
            if !guest_items.contains(&gg.replica_local_id(h)) {
                missing.push((h, format!("item {}", name_of(hg, i.entity))));
            }
        }
        let missing_ids: BTreeSet<u64> = missing.iter().map(|(h, _)| *h).collect();
        let players: Vec<Vec3> = [PlayerSlot::HOST, GUEST]
            .iter()
            .filter_map(|s| host.player_info(*s).map(|p| p.feet))
            .collect();
        for (h, _) in &missing {
            let id = EntityId::from_u64(*h);
            let at = hg
                .alive_items()
                .find(|i| i.entity == id)
                .map(|i| i.position)
                .or_else(|| hg.puppet(id).map(|p| p.position));
            if let Some(at) = at {
                let d = players
                    .iter()
                    .map(|p| p.distance(at))
                    .fold(f32::INFINITY, f32::min);
                let c = self.closest.entry(*h).or_insert(d);
                *c = c.min(d);
            }
        }
        for (h, what) in missing {
            let told = self
                .seat
                .and_then(|s| host.coop_sent_in(PlayerSlot(s), EntityId::from_u64(h)));
            let entry = self.waiting.entry(h).or_insert((time, what));
            if time - entry.0 > 1.0 && !entry.1.contains(" ~") {
                let local = gg.replica_local_id(h);
                let mapped = local != EntityId::from_u64(h);
                let host_at = hg
                    .alive_items()
                    .find(|i| i.entity.to_u64() == h)
                    .map(|i| i.position)
                    .or_else(|| hg.puppet(EntityId::from_u64(h)).map(|p| p.position));
                let near_item = host_at.and_then(|at| {
                    gg.alive_items()
                        .map(|i| i.position.distance(at))
                        .min_by(f32::total_cmp)
                });
                let near_puppet = host_at.and_then(|at| {
                    gg.alive_puppets()
                        .map(|p| p.position.distance(at))
                        .min_by(f32::total_cmp)
                });
                entry.1 = format!(
                    "{} ~ id {h} at {:.1} s the host's record of it went in snapshot/confirmed/latest {:?}; mapped {mapped}, his local id {} (item here {}, puppet here {}), nearest item {:?} m, nearest puppet {:?} m, (last tick, applied, refused) {:?}",
                    entry.1,
                    time - entry.0,
                    told,
                    local.index(),
                    gg.alive_items().any(|i| i.entity == local),
                    gg.puppet(local).is_some(),
                    near_item,
                    near_puppet,
                    self.s.replica_progress()
                );
            }
        }
        let done: Vec<u64> = self.waiting.keys().copied().collect();
        for h in done {
            if missing_ids.contains(&h) {
                continue;
            }
            let (since, what) = self.waiting.remove(&h).unwrap_or_default();
            let closest = self.closest.remove(&h).unwrap_or(f32::INFINITY);
            if here.contains(&h) {
                self.arrived_near.push((time - since, closest));
                if time - since > 1.5 {
                    let st = self.rt.link().endpoint().stats();
                    eprintln!(
                        "GUEST LATE {} came after {:.1} s (seen missing at {since:.1}, there at {time:.1}); his link: {} whole and {} delta snapshots, {} deltas thrown away, loss {:?} permille",
                        what,
                        time - since,
                        st.full_snapshots,
                        st.delta_snapshots,
                        st.dropped_deltas,
                        st.loss_permille
                    );
                }
                self.arrived.push((time - since, what));
            } else {
                self.never_came.push((time - since, what));
            }
        }
    }

    /// Where the things near him went in this frame.
    fn watch_moves(&mut self, host: &PlaySession, host_moved: &BTreeMap<EntityId, f32>, time: f32) {
        let Some(me) = self
            .s
            .player_info(PlayerSlot(self.seat.unwrap_or(GUEST.0)))
            .map(|p| p.feet)
        else {
            return;
        };
        // What the host moved far lately, by the guest's own ids.
        let moved_by_host: BTreeMap<EntityId, f32> = host_moved
            .iter()
            .map(|(h, t)| (self.s.gameplay().replica_local_id(h.to_u64()), *t))
            .collect();
        let _ = (host, time);
        if let Some(was) = self.moves.own_before.replace(me) {
            self.moves.own = self.moves.own.max(was.distance(me));
        }
        let mut now = BTreeMap::new();
        let probes: BTreeMap<EntityId, _> = self
            .rt
            .link()
            .render_time_us()
            .map(|at| self.s.remote_puppet_probe(at))
            .unwrap_or_default()
            .into_iter()
            .map(|r| (self.s.gameplay().replica_local_id(r.key), r))
            .collect();
        for p in self.s.gameplay().alive_puppets().filter(|p| !p.hidden) {
            now.insert(p.entity, p.position);
            let Some(&was) = self.before.get(&p.entity) else {
                continue;
            };
            let moved = p.position.distance(was);
            if p.position.distance(me) < NEAR
                && moved > 1.5 * STEP
                && p.anim == ss2_game::puppet_anim::AnimIntent::Idle
                && !p.in_the_air()
            {
                *self
                    .moves
                    .slides
                    .entry(file_name(p.params_path.as_deref()))
                    .or_default() += STEP;
            }
            if p.position.distance(me) > NEAR || moved < JUMP {
                continue;
            }
            self.moves.jumps += 1;
            // The host moved it so, a moment ago: his own doing (a scripted jump, a teleport).
            if moved_by_host.contains_key(&p.entity) {
                self.moves.host_did += 1;
            }
            if !moved_by_host.contains_key(&p.entity) && moved > self.moves.worst.0 {
                let what = format!(
                    "{} {:.1} m in one frame at {:.0}s, {:.0} m from him",
                    file_name(p.params_path.as_deref()),
                    moved,
                    time,
                    p.position.distance(me)
                );
                self.moves.worst = (moved, what);
            }
        }
        // The host's player, as the guest draws him: no step of a metre that he did not make himself.
        let real = host.player_info(PlayerSlot(0)).map(|p| p.feet);
        if let (Some(was), Some(now)) = (self.moves.host_real, real) {
            self.moves.host_moved_ago = if was.distance(now) > 0.5 {
                0
            } else {
                self.moves.host_moved_ago.saturating_add(1)
            };
        }
        self.moves.host_real = real;
        let drawn_host = self
            .rt
            .link()
            .render_time_us()
            .and_then(|at| {
                self.s
                    .remote_player_probe(at)
                    .into_iter()
                    .find(|(k, _)| *k == 0)
            })
            .map(|(_, feet)| feet);
        if let (Some(was), Some(now)) = (self.moves.host_drawn, drawn_host) {
            let moved = was.distance(now);
            if moved > JUMP && self.moves.host_moved_ago > 30 {
                self.moves.player_jumps += 1;
                self.moves.player_worst = self.moves.player_worst.max(moved);
            }
        }
        self.moves.host_drawn = drawn_host;
        for (id, probe) in &probes {
            let at = host
                .gameplay()
                .puppet(EntityId::from_u64(probe.key))
                .map(|h| h.position);
            match (probe.kind == "stale", at) {
                (true, Some(at)) => {
                    let e = self.moves.stale_host.entry(*id).or_insert((at, at));
                    e.1 = at;
                }
                _ => {
                    // The entry of a puppet that is no longer stale lives one more frame, for the jump that ends it.
                    if self.moves.stale_seen.get(id) == Some(&false) {
                        self.moves.stale_host.remove(id);
                    }
                }
            }
            let was = probe.kind == "stale";
            self.moves.stale_seen.insert(*id, was);
        }
        let mut drawn_now = BTreeMap::new();
        if let Some(backlog) = self.rt.link().render_backlog_us() {
            self.moves.backlog_max.0 = self.moves.backlog_max.0.max(backlog);
            self.moves.backlog_max.1 = self.moves.backlog_max.1.min(backlog);
            self.moves.backlog_sum.0 += backlog.unsigned_abs();
            self.moves.backlog_sum.1 += 1;
        }
        // The app eases what it draws ([`ss2_game::play::coop_predict::Ease`]); the same here, so that what is counted is
        // what a player sees (`SS2_GUEST_EASE=off` counts the steps of the places found without it).
        let ease_on = std::env::var("SS2_GUEST_EASE").map_or(true, |v| v != "off");
        let dt = self.moves.probes.values().next().map_or(STEP, |p| {
            probes
                .values()
                .next()
                .map_or(STEP, |q| {
                    (q.render_us.saturating_sub(p.render_us)) as f32 / 1.0e6
                })
                .clamp(0.0, 0.1)
        });
        self.moves
            .eases
            .retain(|k, _| probes.values().any(|p| p.key == *k));
        for (id, probe) in &probes {
            let Some(found) = probe.drawn else {
                continue;
            };
            let at = if ease_on {
                let e = self
                    .moves
                    .eases
                    .entry(probe.key)
                    .or_insert_with(|| ss2_game::play::coop_predict::Ease::new(found));
                found + e.next(found, dt)
            } else {
                found
            };
            drawn_now.insert(*id, at);
            let Some(&was) = self.moves.drawn_before.get(id) else {
                continue;
            };
            let moved = at.distance(was);
            if moved < JUMP || at.distance(me) > NEAR || moved_by_host.contains_key(id) {
                continue;
            }
            let size =
                usize::from(moved >= 1.5) + usize::from(moved >= 2.0) + usize::from(moved >= 3.0);
            self.moves.drawn_sizes[size] += 1;
            let cause = match self.moves.probes.get(id) {
                Some(a) => {
                    let step = (probe.render_us as i64 - a.render_us as i64) / 1000;
                    let gap = probe.before_us.map_or(0, |t| (probe.newest_us - t) / 1000);
                    // How long it had gone without a snapshot before this frame, in 100 ms, and whether the host's puppet
                    // moved on while the guest had none (it was left out while it changed) or stood still.
                    let silent = a.render_us.saturating_sub(a.newest_us) / 100_000;
                    let host_moves = match self.moves.stale_host.get(id) {
                        Some((first, last)) if first.distance(*last) > 1.0 => {
                            "the host's puppet moved over a metre meanwhile"
                        }
                        Some(_) => "the host's puppet stood still meanwhile",
                        None => "no silence before",
                    };
                    format!(
                        "{} -> {} (silent {}00 ms, {host_moves}){}{}{}",
                        a.kind,
                        probe.kind,
                        silent,
                        if probe.newest_us != a.newest_us {
                            ", a snapshot came"
                        } else {
                            ""
                        },
                        if (step - 17).abs() > 6 {
                            ", the clock stepped"
                        } else {
                            ""
                        },
                        if gap > 50 {
                            ", snapshots over 50 ms apart"
                        } else {
                            ""
                        },
                    )
                }
                None => "new".to_string(),
            };
            let e = self
                .moves
                .causes
                .entry(cause)
                .or_insert((0, 0.0, String::new()));
            e.0 += 1;
            if moved > e.1 {
                let file = self
                    .s
                    .gameplay()
                    .puppet(*id)
                    .and_then(|p| p.params_path.as_deref().map(|f| file_name(Some(f))))
                    .unwrap_or_default();
                e.1 = moved;
                e.2 = format!("{file} at {time:.0}s");
            }
        }
        self.moves.drawn_before = drawn_now;
        self.before = now;
        self.moves.probes = probes;
    }
}

/// What a player can meet or see of the world of `g`, as text by the identity of each thing.
fn name_of(g: &GameplayWorld, id: EntityId) -> String {
    format!("{}#{}", g.entity_name(id).unwrap_or("?"), id.index())
}

/// The barrier fields that stop somebody, as numbers rounded to a decimetre, in a fixed order.
fn rounded_outline(g: &GameplayWorld) -> Vec<String> {
    let r = |v: Vec3| format!("({:.1}, {:.1}, {:.1})", v.x, v.y, v.z);
    let mut all: Vec<String> = g
        .barrier_set()
        .outline()
        .into_iter()
        .map(|(custom, faces, lo, hi)| format!("custom {custom} faces {faces} {} {}", r(lo), r(hi)))
        .collect();
    all.sort();
    all
}

/// What `a` has that `b` has not.
fn only_in(a: &[String], b: &[String]) -> String {
    let mut left: Vec<&String> = a.iter().collect();
    for x in b {
        if let Some(i) = left.iter().position(|y| *y == x) {
            left.remove(i);
        }
    }
    format!("{left:?}")
}

/// A puppet's label: its file and its entity.
fn puppet_label(g: &GameplayWorld, id: EntityId) -> String {
    let file = g.puppet(id).and_then(|p| p.params_path.as_deref());
    format!("{}#{}", file_name(file), id.index())
}

/// Everything that differs between `host` and `guest`, by key.
fn differences(
    host: &PlaySession,
    guest: &PlaySession,
    slow: f32,
    speeds: &BTreeMap<EntityId, f32>,
    seat: Option<u8>,
) -> BTreeMap<String, String> {
    let budget = seat.and_then(|s| host.coop_budget_stats(PlayerSlot(s)));
    let mut out = BTreeMap::new();
    let (hg, gg) = (host.gameplay(), guest.gameplay());
    // ---- the players
    for slot in host.seated() {
        let who = format!("player {}", slot.0);
        let (Some(h), Some(g)) = (host.player_info(slot), guest.player_info(slot)) else {
            out.insert(format!("{who} seated"), "not seated on the guest".into());
            continue;
        };
        if h.alive != g.alive {
            out.insert(
                format!("{who} alive"),
                format!("host {} guest {}", h.alive, g.alive),
            );
        }
        if h.health != g.health || h.armor != g.armor {
            out.insert(
                format!("{who} vitals"),
                format!(
                    "host {}/{} guest {}/{}",
                    h.health, h.armor, g.health, g.armor
                ),
            );
        }
        let far = h.feet.distance(g.feet);
        if far > 1.5 + 4.0 * slow {
            out.insert(
                format!("{who} place"),
                format!("host {:.1} guest {:.1} ({far:.1} m)", h.feet, g.feet),
            );
        }
        if h.held_weapon != g.held_weapon {
            out.insert(
                format!("{who} weapon"),
                format!("host {:?} guest {:?}", h.held_weapon, g.held_weapon),
            );
        }
    }
    let (hs, gs) = (host.stats(), guest.stats());
    if hs.kills != gs.kills {
        out.insert(
            "count kills".into(),
            format!("host {} guest {}", hs.kills, gs.kills),
        );
    }
    if hs.score != gs.score {
        out.insert(
            "count score".into(),
            format!("host {} guest {}", hs.score, gs.score),
        );
    }
    if host.game_over() != guest.game_over() {
        out.insert(
            "count game_over".into(),
            format!("host {} guest {}", host.game_over(), guest.game_over()),
        );
    }
    if hg.secrets_found() != gg.secrets_found() || hg.secrets_total() != gg.secrets_total() {
        out.insert(
            "count secrets".into(),
            format!(
                "host {} of {} guest {} of {}",
                hg.secrets_found(),
                hg.secrets_total(),
                gg.secrets_found(),
                gg.secrets_total()
            ),
        );
    }
    // ---- what is in the world
    let (hc, gc) = (hg.replica_capture(), gg.replica_capture());
    let guest_puppets: BTreeMap<EntityId, &_> = gc.puppets.iter().map(|p| (p.id, p)).collect();
    let mut matched = BTreeSet::new();
    for hp in &hc.puppets {
        let local = gg.replica_local_id(hp.id.to_u64());
        let label = puppet_label(hg, hp.id);
        let Some(gp) = guest_puppets.get(&local) else {
            if hp.alive && !hp.hidden {
                out.insert(
                    format!("puppet {label} missing"),
                    format!(
                        "host alive at {:.1}, none on the guest; made by {} kind {:#x}, riding {:?}, {:.0} m from his seat; the host's last snapshot to him {:?}",
                        hp.position,
                        name_of(hg, hp.spawner),
                        hp.kind,
                        hg.ride_of(hp.id).map(|(r, s)| (puppet_label(hg, r), name_of(hg, hg.spawner_of(r)), s)),
                        guest.feet().distance(hp.position),
                        budget,
                    ),
                );
            }
            continue;
        };
        matched.insert(local);
        if hp.kind != gp.kind {
            out.insert(
                format!("puppet {label} kind"),
                format!("host {:#x} guest {:#x}", hp.kind, gp.kind),
            );
        }
        if hp.alive != gp.alive {
            out.insert(
                format!("puppet {label} alive"),
                format!("host {} guest {}", hp.alive, gp.alive),
            );
        }
        if hp.hidden != gp.hidden {
            out.insert(
                format!("puppet {label} hidden"),
                format!("host {} guest {}", hp.hidden, gp.hidden),
            );
        }
        // A big body under steady fire is a shot or two apart (T08-117): a third of a per cent is the same health.
        let tolerance = 1.0 + 0.003 * hg.puppet(hp.id).map_or(0.0, |p| p.max_health);
        if (hp.health - gp.health).abs() > tolerance && hp.alive == gp.alive {
            out.insert(
                format!("puppet {label} health"),
                format!("host {:.0} guest {:.0}", hp.health, gp.health),
            );
        }
        let speed = hg
            .puppet(hp.id)
            .map_or(0.0, |p| p.velocity.length())
            .max(speeds.get(&hp.id).copied().unwrap_or(0.0));
        let far = hp.position.distance(gp.position);
        if hp.alive && far > 1.0 + (0.6 + slow) * speed {
            out.insert(
                format!("puppet {label} place"),
                format!(
                    "host {:.1} guest {:.1} ({far:.1} m, host speed {speed:.1})",
                    hp.position, gp.position
                ),
            );
        }
        if hp.alive && hp.intent != gp.intent && slow == 0.0 {
            out.insert(
                format!("puppet {label} animation"),
                format!("host {:?} guest {:?}", hp.intent, gp.intent),
            );
        }
        if hp.tools != gp.tools {
            out.insert(
                format!("puppet {label} tools"),
                format!("host {:?} guest {:?}", hp.tools, gp.tools),
            );
        }
        if hp.burning != gp.burning && hp.alive {
            out.insert(
                format!("puppet {label} burning"),
                format!("host {} guest {}", hp.burning, gp.burning),
            );
        }
    }
    for gp in &gc.puppets {
        if !matched.contains(&gp.id) && gp.alive && !gp.hidden {
            out.insert(
                format!("puppet {} extra", puppet_label(gg, gp.id)),
                format!("only on the guest, at {:.1}", gp.position),
            );
        }
    }
    for (name, hs, gs) in [
        ("item", &hc.items, &gc.items),
        ("prop", &hc.props, &gc.props),
    ] {
        let guests: BTreeMap<EntityId, &_> = gs.iter().map(|b| (b.id, b)).collect();
        let mut matched = BTreeSet::new();
        for hb in hs {
            let local = gg.replica_local_id(hb.id.to_u64());
            let label = format!("{}#{}", hg.entity_name(hb.id).unwrap_or("?"), hb.id.index());
            let Some(gb) = guests.get(&local) else {
                if !hb.destroyed {
                    out.insert(
                        format!("{name} {label} missing"),
                        format!(
                            "host at {:.1}, made by {} as {:?}, taken {:#b}, {:.0} m from his seat; the host's last snapshot to him {:?}",
                            hb.position,
                            name_of(hg, hb.spawner),
                            hb.made_as,
                            hb.taken,
                            guest.feet().distance(hb.position),
                            budget,
                        ),
                    );
                }
                continue;
            };
            matched.insert(local);
            if hb.destroyed != gb.destroyed {
                out.insert(
                    format!("{name} {label} destroyed"),
                    format!("host {} guest {}", hb.destroyed, gb.destroyed),
                );
            }
            if hb.taken != gb.taken {
                out.insert(
                    format!("{name} {label} taken"),
                    format!("host {:#b} guest {:#b}", hb.taken, gb.taken),
                );
            }
            let far = hb.position.distance(gb.position);
            if far > 1.0 + 3.0 * slow && !hb.destroyed {
                out.insert(
                    format!("{name} {label} place"),
                    format!(
                        "host {:.1} guest {:.1} ({far:.1} m)",
                        hb.position, gb.position
                    ),
                );
            }
        }
        for gb in gs {
            if !matched.contains(&gb.id) && !gb.destroyed {
                out.insert(
                    format!("{name} {} extra", name_of(gg, gb.id)),
                    format!("only on the guest at {:.1}", gb.position),
                );
            }
        }
    }
    let phases = |v: &[(EntityId, u16)]| v.iter().copied().collect::<BTreeMap<_, _>>();
    let (hb, gb) = (phases(&hc.breakables), phases(&gc.breakables));
    for id in hb.keys().chain(gb.keys()).collect::<BTreeSet<_>>() {
        if hb.get(id) != gb.get(id) {
            out.insert(
                format!("breakable {}", name_of(hg, *id)),
                format!("host phase {:?} guest {:?}", hb.get(id), gb.get(id)),
            );
        }
    }
    for (id, hd) in &hc.doors {
        match gc.doors.iter().find(|(g, _)| g == id) {
            Some((_, gd)) if gd.state == hd.state && gd.locked == hd.locked => {}
            Some((_, gd)) => {
                out.insert(
                    format!("door {}", name_of(hg, *id)),
                    format!(
                        "host {:?} locked {} guest {:?} locked {}",
                        hd.state, hd.locked, gd.state, gd.locked
                    ),
                );
            }
            None => {
                out.insert(
                    format!("door {}", name_of(hg, *id)),
                    "none on the guest".into(),
                );
            }
        }
    }
    for (id, hm) in &hc.movers {
        match gc.movers.iter().find(|(g, _)| g == id) {
            Some((_, gm)) if gm.state == hm.state && gm.clip == hm.clip => {}
            Some((_, gm)) => {
                out.insert(
                    format!("mover {}", name_of(hg, *id)),
                    format!(
                        "host {:?} clip {:?} guest {:?} clip {:?}",
                        hm.state, hm.clip, gm.state, gm.clip
                    ),
                );
            }
            None => {
                out.insert(
                    format!("mover {}", name_of(hg, *id)),
                    "none on the guest".into(),
                );
            }
        }
    }
    if hc.portals != gc.portals {
        let near = |a: &(EntityId, bool, f32), b: &(EntityId, bool, f32)| a.0 == b.0 && a.1 == b.1;
        let differs = hc.portals.len() != gc.portals.len()
            || hc.portals.iter().zip(&gc.portals).any(|(a, b)| !near(a, b));
        if differs {
            out.insert(
                "portal".into(),
                format!(
                    "host {:?} guest {:?}",
                    hc.portals
                        .iter()
                        .map(|p| (p.0.index(), p.1))
                        .collect::<Vec<_>>(),
                    gc.portals
                        .iter()
                        .map(|p| (p.0.index(), p.1))
                        .collect::<Vec<_>>()
                ),
            );
        }
    }
    if hc.effects != gc.effects {
        let at: Vec<usize> = (0..hc.effects.len().max(gc.effects.len()))
            .filter(|&i| hc.effects.get(i) != gc.effects.get(i))
            .collect();
        out.insert(
            "effect".into(),
            format!(
                "{} of {} effect entities differ: {:?}",
                at.len(),
                hc.effects.len(),
                &at[..at.len().min(6)]
            ),
        );
    }
    // T08-117: what flies near the guest (a boss's shots), by class; two or more apart is told.
    let flying = |s: &PlaySession, near: Vec3| {
        let mut by: BTreeMap<String, u32> = BTreeMap::new();
        for p in s.projectiles().views() {
            if p.position.distance(near) < 140.0 {
                *by.entry(format!("{:?}", p.source)).or_default() += 1;
            }
        }
        by
    };
    let at = guest.feet();
    let (hf, gf) = (flying(host, at), flying(guest, at));
    for source in hf.keys().chain(gf.keys()).collect::<BTreeSet<_>>() {
        let (h, g) = (
            hf.get(source).copied().unwrap_or(0),
            gf.get(source).copied().unwrap_or(0),
        );
        if h.abs_diff(g) >= 2 + 2 * u32::from(slow > 0.0) {
            out.insert(
                format!("projectile {source}"),
                format!("host {h} guest {g} within 140 m of him"),
            );
        }
    }
    let (hs, gs) = (&hc.switches, &gc.switches);
    if hs.on != gs.on {
        out.insert(
            "switch fields".into(),
            format!("host {:?} guest {:?}", hs.on, gs.on),
        );
    }
    // A shake dies away on both machines on its own: a few units apart is the same shake.
    let shakes_apart = hs.shakes.len() != gs.shakes.len()
        || hs
            .shakes
            .iter()
            .zip(&gs.shakes)
            .any(|(h, g)| h.abs_diff(*g) > 24 || (*h == 0) != (*g == 0));
    if shakes_apart {
        out.insert(
            "switch shakes".into(),
            format!("host {:?} guest {:?}", hs.shakes, gs.shakes),
        );
    }
    for (what, h, g) in [
        ("hidden", &hs.hidden, &gs.hidden),
        ("usage", &hs.usage, &gs.usage),
        ("mini_bosses", &hs.mini_bosses, &gs.mini_bosses),
        ("invulnerable", &hs.invulnerable, &gs.invulnerable),
    ] {
        let h: BTreeSet<EntityId> = h
            .iter()
            .map(|id| gg.replica_local_id(id.to_u64()))
            .collect();
        let g: BTreeSet<EntityId> = g.iter().copied().collect();
        if h != g {
            let only = |a: &BTreeSet<EntityId>, b: &BTreeSet<EntityId>| {
                a.difference(b)
                    .take(5)
                    .map(|id| name_of(gg, *id))
                    .collect::<Vec<_>>()
            };
            out.insert(
                format!("switch {what}"),
                format!(
                    "only host {:?}, only guest {:?}",
                    only(&h, &g),
                    only(&g, &h)
                ),
            );
        }
    }
    let boss = |b: &Option<(EntityId, String)>| {
        b.as_ref()
            .map(|(id, t)| (gg.replica_local_id(id.to_u64()), t.clone()))
    };
    if boss(&hs.boss) != gs.boss {
        out.insert(
            "switch boss".into(),
            format!("host {:?} guest {:?}", hs.boss, gs.boss),
        );
    }
    if hc.body_tools != gc.body_tools {
        out.insert("body tools".into(), "the tools the dead hold differ".into());
    }
    if hc.corpses.len() != gc.corpses.len() {
        out.insert(
            "corpses".into(),
            format!("host {} guest {}", hc.corpses.len(), gc.corpses.len()),
        );
    }
    let (hp, gp) = (&hc.progress, &gc.progress);
    if hp.chapter != gp.chapter {
        out.insert(
            "progress chapter".into(),
            format!("host {:?} guest {:?}", hp.chapter, gp.chapter),
        );
    }
    if hp.level_exit != gp.level_exit {
        out.insert(
            "progress level_exit".into(),
            format!("host {:?} guest {:?}", hp.level_exit, gp.level_exit),
        );
    }
    if hp.counter != gp.counter {
        out.insert(
            "progress counter".into(),
            format!("host {:?} guest {:?}", hp.counter, gp.counter),
        );
    }
    let timer = match (hp.timer, gp.timer) {
        (None, None) => false,
        (Some(a), Some(b)) => (a.0 - b.0).abs() > 1.5 + 4.0 * slow || (a.1 - b.1).abs() > 0.01,
        _ => true,
    };
    if timer {
        out.insert(
            "progress timer".into(),
            format!("host {:?} guest {:?}", hp.timer, gp.timer),
        );
    }
    // ---- what scripts did that is neither a body nor a switch
    for (what, h, g) in [
        (
            "music",
            format!("{:?}", hg.music_sync()),
            format!("{:?}", gg.music_sync()),
        ),
        (
            "mission",
            format!("{:?}", hg.mission_sync()),
            format!("{:?}", gg.mission_sync()),
        ),
        (
            "static sounds",
            format!("{:?}", hg.looping_static_sounds()),
            format!("{:?}", gg.looping_static_sounds()),
        ),
        (
            "camera",
            format!("{:?}", hg.current_camera().map(|c| c.entity)),
            format!("{:?}", gg.current_camera().map(|c| c.entity)),
        ),
        (
            "boss bar",
            format!("{:?}", hg.boss_bar().map(|(t, f)| (t, (f * 50.0).round()))),
            format!("{:?}", gg.boss_bar().map(|(t, f)| (t, (f * 50.0).round()))),
        ),
        (
            "bars",
            format!("{}", hg.mini_boss_bars().len()),
            format!("{}", gg.mini_boss_bars().len()),
        ),
        (
            "barriers",
            only_in(&rounded_outline(hg), &rounded_outline(gg)),
            only_in(&rounded_outline(gg), &rounded_outline(hg)),
        ),
    ] {
        if h != g {
            let cut = |s: String| s.chars().take(700).collect::<String>();
            out.insert(
                format!("script {what}"),
                format!("host {} guest {}", cut(h), cut(g)),
            );
        }
    }
    let clips = |g: &GameplayWorld| -> BTreeMap<EntityId, String> {
        g.script_animated()
            // What a character plays is compared with the characters (their animation), by their own ids.
            .filter(|id| g.puppet(*id).is_none())
            // One that is gone and left a clip behind is no model that shows.
            .filter(|id| g.entity_name(*id).is_some() || g.static_model_now(*id).is_some())
            .filter_map(|id| {
                let showing = g.script_clips_showing(id);
                if showing.is_empty() {
                    return None;
                }
                let now = g.static_model_now(id).map(|m| file_name(Some(m)));
                Some((id, format!("{now:?} {showing:?}")))
            })
            .collect()
    };
    let (hcl, gcl) = (clips(hg), clips(gg));
    // The guest's id of what the host made is its own: look it up by the host's.
    let mut matched = BTreeSet::new();
    for (id, h) in &hcl {
        let local = gg.replica_local_id(id.to_u64());
        matched.insert(local);
        if Some(h) != gcl.get(&local) {
            out.insert(
                format!("script clip {}", name_of(hg, *id)),
                format!("host {:?} guest {:?}", h, gcl.get(&local)),
            );
        }
    }
    for (id, g) in &gcl {
        if !matched.contains(id) {
            out.insert(
                format!("script clip {}", name_of(gg, *id)),
                format!("host None guest {g:?}"),
            );
        }
    }
    for (id, _, on, _) in hg.force_fields() {
        let guest_on = gg
            .force_fields()
            .find(|(g, ..)| *g == id)
            .map(|(_, _, on, _)| on);
        if guest_on != Some(on) {
            out.insert(
                format!("force field {}", name_of(hg, id)),
                format!("host {on} guest {guest_on:?}"),
            );
        }
    }
    // ---- the collision world: what stops a player or lets him through
    let (hh, gh) = (colliders_of(hg), colliders_of(gg));
    for key in hh.keys().chain(gh.keys()).collect::<BTreeSet<_>>() {
        if hh.get(key) != gh.get(key) {
            let id = EntityId::from_u64(*key);
            out.insert(
                format!("collision {}", name_of(hg, id)),
                format!("host {:?} guest {:?}", hh.get(key), gh.get(key)),
            );
        }
    }
    out
}

/// `text` with every number in it cut to two decimals: two floats that print differently are the same here.
fn rounded(text: &str) -> String {
    let mut out = String::new();
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        if word.is_empty() {
            return;
        }
        match word.parse::<f32>() {
            Ok(v) if word.contains('.') || word.contains('e') => {
                let v = if v.abs() < 0.005 { 0.0 } else { v };
                out.push_str(&format!("{v:.2}"));
            }
            _ => out.push_str(word),
        }
        word.clear();
    };
    for c in text.chars() {
        if c.is_ascii_digit() || matches!(c, '.' | '-' | 'e') {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
            out.push(c);
        }
    }
    flush(&mut word, &mut out);
    out
}

/// What each door and mover collides with now: its colliders by the entity, rounded.
fn colliders_of(g: &GameplayWorld) -> BTreeMap<u64, Vec<String>> {
    let mut out: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    let wanted: BTreeSet<u64> = g
        .doors()
        .map(|(id, _)| id.to_u64())
        .chain(g.movers().map(|(id, _)| id.to_u64()))
        .collect();
    for c in g.colliders() {
        let DynamicCollider {
            id,
            shape,
            position,
            layers,
            ..
        } = c;
        if wanted.contains(&id.0) {
            // A door in the middle of its move differs by what the clock says: to a quarter of a metre.
            let q = |v: f32| (v * 4.0).round() / 4.0;
            out.entry(id.0).or_default().push(rounded(&format!(
                "{layers:?} {shape:?} at ({}, {}, {})",
                q(position.x),
                q(position.y),
                q(position.z)
            )));
        }
    }
    for v in out.values_mut() {
        v.sort();
    }
    out
}

/// The run of one level from one start, with a host and its guests.
struct Run {
    d: Driver,
    clock: Arc<AtomicU64>,
    net: LoopbackNet,
    server: PeerId,
    guests: Vec<Guest>,
    level: String,
    nav: NavGraph,
    asks: Arc<Asks>,
    tried: BTreeSet<(EntityId, String)>,
    /// When something new happened last, seconds.
    news: f32,
    /// When each enemy was first seen.
    born: BTreeMap<EntityId, f32>,
    chapters: BTreeSet<String>,
    current: Option<EntityId>,
    /// When a chapter began, seconds, and the late guest that is to join in it.
    chapter_at: f32,
    late_pending: bool,
    died: bool,
    /// Where each puppet of the host was a frame ago, and when it last moved far.
    host_before: BTreeMap<EntityId, Vec3>,
    host_moved: BTreeMap<EntityId, f32>,
    /// How fast each of the host's puppets went over the last second, metres a second.
    host_speed: BTreeMap<EntityId, f32>,
    seeds: u64,
    /// The most living characters the host had at once.
    peak: usize,
    /// The tool keeps the guest at full health (T08-117 lets him be hurt).
    mend_guest: bool,
    /// T08-119: what the host's loop cost, by how many guests were seated.
    costs: BTreeMap<usize, Cost>,
    /// T08-119: the start of the level has been looked at.
    spread_done: bool,
    /// T08-119: the kilobytes a second the host's link sent, every half second.
    sent: Vec<u32>,
}

/// T08-119: the host's wall time in microseconds, one entry per frame, snapshot tick or game tick.
#[derive(Default)]
struct Cost {
    frames: Vec<u32>,
    sends: Vec<u32>,
    steps: Vec<u32>,
}

/// The mean, the 99th percentile and the most of `v`.
fn spread_of(v: &mut [u32]) -> String {
    if v.is_empty() {
        return "none".into();
    }
    v.sort_unstable();
    let mean = v.iter().map(|x| u64::from(*x)).sum::<u64>() / v.len() as u64;
    format!(
        "mean {mean} p99 {} max {} ({} samples)",
        v[(v.len() * 99 / 100).min(v.len() - 1)],
        v[v.len() - 1],
        v.len()
    )
}

impl Run {
    fn start(level: &str, chapter: Option<&str>, asks: Arc<Asks>) -> Option<Self> {
        Self::start_with(level, chapter, asks, |_| {})
    }

    /// [`Self::start`], the app made ready by `with` before it loads the level.
    fn start_with(
        level: &str,
        chapter: Option<&str>,
        asks: Arc<Asks>,
        with: impl FnOnce(&mut App),
    ) -> Option<Self> {
        let clock = Arc::new(AtomicU64::new(1_000_000));
        let net = LoopbackNet::new();
        let ht = net.node();
        let server = ht.peer_id();
        let mut hand = (clock.clone(), Some(ht));
        let d = Driver::start_with(level, chapter, |a, _| {
            with(a);
            let (clock, ht) = &mut hand;
            let ht = ht.take().expect("once");
            let boxed: Box<dyn Transport> = Box::new(ht);
            // T08-119: the app has put its own limit (4) in when it started: a pack of more asks for a larger one.
            if let Some(n) = std::env::var("SS2_GUEST_MAXP")
                .ok()
                .and_then(|n| n.parse::<u8>().ok())
            {
                crate::coop_net::set_max_players(n);
            }
            let mut host = CoopApp::host_for_test(boxed, AppClock::manual(clock.clone()), "Host");
            // T08-121: `SS2_DUO_DEDICATED` makes it a dedicated server (seat 0 empty).
            if std::env::var_os("SS2_DUO_DEDICATED").is_some() {
                host.serve_dedicated_for_test();
            }
            a.coop = Some(host);
        })?;
        let mut d = d;
        // As the app does once it has drawn the doors.
        let levels = d.a.levels.clone();
        if let Some(vfs) = levels.vfs() {
            crate::door_render::make_solid(vfs, d.playing_mut().session.gameplay_mut());
        }
        d.refill_to_the_most();
        let nav = city::navigation(level);
        Some(Self {
            d,
            clock,
            net,
            server,
            guests: Vec::new(),
            level: level.to_owned(),
            nav,
            asks,
            tried: BTreeSet::new(),
            news: 0.0,
            born: BTreeMap::new(),
            chapters: BTreeSet::new(),
            current: None,
            chapter_at: 0.0,
            late_pending: false,
            died: false,
            host_before: BTreeMap::new(),
            host_moved: BTreeMap::new(),
            host_speed: BTreeMap::new(),
            seeds: 100,
            peak: 0,
            mend_guest: true,
            costs: BTreeMap::new(),
            spread_done: false,
            sent: Vec::new(),
        })
    }

    fn time(&self) -> f32 {
        self.d.time()
    }

    fn g(&self) -> &GameplayWorld {
        self.d.session().gameplay()
    }

    fn chapter(&self) -> String {
        let g = self.g();
        let current = g.current_chapter().and_then(|c| g.entity_name(c));
        current.unwrap_or("-").to_owned()
    }

    /// A guest joins now, on the link the run asks for.
    fn join(&mut self, name: &'static str) {
        let levels = self.d.a.levels.clone();
        let began = Instant::now();
        let s = guest_session(&levels, &self.level);
        let built = began.elapsed();
        self.seeds += 1;
        let cfg = if self.asks.bad_last && name != "Cy" {
            LinkConfig::default()
        } else {
            self.asks.link.clone()
        };
        let t = Bursty::new(
            Impaired::new(self.net.node(), cfg, self.seeds),
            self.asks.bursts && !(self.asks.bad_last && name != "Cy"),
            self.seeds,
        );
        let now = self.clock.load(Ordering::Relaxed);
        let rt = client_over(t, self.server, name, now);
        self.guests.push(Guest {
            name,
            rt,
            s,
            born: now,
            first: None,
            ledger: Ledger::default(),
            before: BTreeMap::new(),
            moves: Moves::default(),
            said: 0,
            bytes: 0,
            rate: Vec::new(),
            delay: 0,
            cost: Vec::new(),
            seat: None,
            built,
            waiting: BTreeMap::new(),
            closest: BTreeMap::new(),
            arrived_near: Vec::new(),
            arrived: Vec::new(),
            never_came: Vec::new(),
            frames: 0,
            dt: STEP,
            play: None,
            hops: false,
            exit_event: None,
        });
    }

    /// One frame of everything: the host's app, then each guest.
    fn step(&mut self) -> bool {
        let Some(now) = self.before_frame() else {
            return false;
        };
        let began = Instant::now();
        let ok = self.d.frame();
        self.note_cost(began.elapsed());
        self.after_frame(now, ok)
    }

    /// T08-119: what the host's frame cost, with this many guests seated.
    fn note_cost(&mut self, wall: std::time::Duration) {
        let Some(c) = self.d.a.coop.as_mut().and_then(|c| c.host_cost()) else {
            return;
        };
        let n = self.guests.iter().filter(|g| g.seat.is_some()).count();
        let e = self.costs.entry(n).or_default();
        e.frames.push(wall.as_micros() as u32);
        if c.sends > 0 {
            e.sends.push((c.send_ns / u64::from(c.sends) / 1000) as u32);
        }
        if c.ticks > 0 {
            e.steps.push((c.step_ns / u64::from(c.ticks) / 1000) as u32);
        }
    }

    /// T08-119: where the seats stand, how far from each other and from the place, whether each has a floor under him.
    fn spread(&self, tag: &str) {
        let session = self.d.session();
        let place = self
            .g()
            .current_chapter()
            .and_then(|c| self.g().chapter_position(c));
        let world = session.collision_world();
        let mut seats = Vec::new();
        let mut at = Vec::new();
        for slot in session.seated() {
            let Some(p) = session.player_info(slot) else {
                continue;
            };
            let floor = floor_under(world, p.feet + Vec3::Y * 0.5, 3.0).is_some();
            seats.push(format!(
                "{}: {:.1} m from the place{}{}",
                slot.0,
                place.map_or(0.0, |q| q.distance(p.feet)),
                if floor { "" } else { ", NO FLOOR" },
                if p.alive { "" } else { ", dead" }
            ));
            if p.alive {
                at.push((slot.0, p.feet));
            }
        }
        let mut closest = (f32::MAX, 0, 0);
        for (i, (a, pa)) in at.iter().enumerate() {
            for (b, pb) in &at[i + 1..] {
                let d = pa.distance(*pb);
                if d < closest.0 {
                    closest = (d, *a, *b);
                }
            }
        }
        eprintln!(
            "GUEST SPREAD {} {tag} t={:.0} {}: seats {seats:?}; closest pair {:.2} m (seats {} and {})",
            self.level,
            self.time(),
            self.chapter(),
            closest.0,
            closest.1,
            closest.2
        );
    }

    /// What comes before the host's frame: the clock goes on, a guest the tool keeps alive is mended. `None` when the
    /// level is over.
    fn before_frame(&mut self) -> Option<u64> {
        // The statistics are up: the tool does not read them away, it looks at what the guests were told.
        if self.d.a.level_end.is_some() {
            return None;
        }
        let now = self.clock.fetch_add(FRAME_US, Ordering::Relaxed) + FRAME_US;
        // A guest the tool keeps alive.
        if self.mend_guest && !self.dying() {
            let (h, a) = (ss2_game::player::MAX_HEALTH, ss2_game::player::MAX_ARMOR);
            let seats: Vec<u8> = self.guests.iter().filter_map(|g| g.seat).collect();
            let session = &mut self.d.playing_mut().session;
            for seat in seats {
                let alive = session
                    .player_info(PlayerSlot(seat))
                    .is_some_and(|p| p.alive);
                if alive {
                    session.as_seat(PlayerSlot(seat), |s| s.set_vitals(h, a));
                }
            }
        }
        Some(now)
    }

    /// What comes after the host's frame: what its puppets did, and the guests' frames.
    fn after_frame(&mut self, now: u64, ok: bool) -> bool {
        let time = self.time();
        // What the host's puppets did this frame.
        let mut now_at = BTreeMap::new();
        if let Some(p) = self.d.playing() {
            for p in p.session.gameplay().alive_puppets() {
                now_at.insert(p.entity, p.position);
                if let Some(&was) = self.host_before.get(&p.entity) {
                    let step = was.distance(p.position);
                    if step > 0.6 * JUMP {
                        self.host_moved.insert(p.entity, time);
                    }
                    // A quick average of the last second.
                    let v = self.host_speed.entry(p.entity).or_default();
                    *v += (step / STEP - *v) * (STEP / 1.0);
                }
            }
        }
        self.host_before = now_at;
        self.host_moved.retain(|_, t| time - *t < 4.0);
        if let Some(p) = self.d.playing() {
            for g in &mut self.guests {
                g.frame(now, &p.session, &self.host_moved, time);
            }
        }
        ok
    }

    /// The guest is dead on purpose just now.
    fn dying(&self) -> bool {
        self.died && self.time() < self.asks.dies + 8.0
    }

    /// Put the one who acts at `feet`.
    fn actor_to(&mut self, feet: Vec3) {
        let guest = self.asks.guest_does && self.guests.iter().any(|g| g.seat == Some(GUEST.0));
        if guest {
            self.d
                .playing_mut()
                .session
                .as_seat(GUEST, |s| s.teleport(feet));
        } else {
            self.d.teleport(feet);
        }
    }

    fn actor_feet(&self) -> Vec3 {
        let session = self.d.session();
        if self.asks.guest_does
            && let Some(p) = session.player_info(GUEST)
        {
            return p.feet;
        }
        session.feet()
    }

    /// Look at the two worlds.
    fn look(&mut self) {
        let time = self.time();
        let slow = if self.asks.link.latency_us > 0 {
            0.4
        } else {
            0.0
        };
        if let Some(out) = self.d.a.coop.as_ref().and_then(|c| c.host_out_per_sec()) {
            self.sent.push((out / 1000) as u32);
        }
        let session = &self.d.playing().expect("playing").session;
        self.peak = self.peak.max(session.gameplay().alive_puppets().count());
        for g in &mut self.guests {
            // A guest that has not got a snapshot yet shows nothing to compare.
            if g.first.is_none() {
                continue;
            }
            let found = differences(session, &g.s, slow, &self.host_speed, g.seat);
            g.ledger.note(time, found);
        }
    }

    /// The chapter changed: where do the seats stand.
    fn chapter_changes(&mut self) {
        let chapter = self.chapter();
        let current = self.g().current_chapter();
        if current == self.current {
            return;
        }
        let place = current.and_then(|c| self.g().chapter_position(c));
        let session = self.d.session();
        let host_at = session.feet();
        let guest_at = session.player_info(GUEST).map(|p| p.feet);
        let far = |at: Vec3| place.map_or(0.0, |p| p.distance(at));
        eprintln!(
            "GUEST chapter {chapter} at {:.0} s: host seat {:.0} m from its place, guest seat {}",
            self.time(),
            far(host_at),
            guest_at.map_or("none".into(), |a| format!("{:.0} m", far(a)))
        );
        let first = self.current.is_none();
        self.current = current;
        self.chapters.insert(chapter.clone());
        self.chapter_at = self.time();
        self.late_pending = self.asks.late > 0.0;
        if !first {
            let actor = self.actor_feet();
            if let Some(place) = place
                && place.distance(actor) > ELSEWHERE
            {
                self.actor_to(place + Vec3::Y * 0.05);
            }
        }
        self.news = self.time();
    }

    /// Take away an enemy that has had its time.
    fn kill_old(&mut self) {
        let now = self.time();
        let evil: Vec<EntityId> = self
            .g()
            .alive_puppets()
            .filter(|p| p.present())
            .filter(|p| p.alignment == ss2_game::entities::Alignment::Evil && !p.passive)
            .map(|p| p.entity)
            .collect();
        let mut old = Vec::new();
        for id in evil {
            let born = *self.born.entry(id).or_insert(now);
            if now - born > self.asks.lives {
                old.push(id);
            }
        }
        for id in old {
            if std::env::var_os("SS2_GUEST_KILLS").is_some() {
                let g = self.g();
                eprintln!(
                    "GUEST KILL t={now:.0} {} born {:.0}",
                    puppet_label(g, id),
                    self.born.get(&id).copied().unwrap_or(0.0)
                );
            }
            self.kill(id);
            self.news = now;
        }
    }

    fn kill(&mut self, id: EntityId) {
        let session = &mut self.d.playing_mut().session;
        let mut all = vec![id];
        all.extend(session.gameplay().riders_of(id));
        for id in all {
            let Some(body) = session.gameplay().puppet(id) else {
                continue;
            };
            let target = body.target_id();
            for body in session.gameplay_mut().damage_targets_mut() {
                if body.target_id() == target {
                    let point = body.position();
                    body.receive_damage(DamageHit {
                        impulse: None,
                        amount: i32::MAX as f32,
                        damage_type: DamageType::Piercing,
                        dealer: ss2_game::play::PLAYER_TARGET,
                        direction: Vec3::NEG_Z,
                        point,
                    });
                }
            }
        }
    }

    /// What the tool does in a frame of its own.
    fn tend(&mut self) {
        if !self.spread_done
            && !self.guests.is_empty()
            && self.guests.iter().all(|g| g.first.is_some())
            && self.time() > 3.0
        {
            self.spread_done = true;
            self.spread("start");
        }
        self.chapter_changes();
        self.kill_old();
        let time = self.time();
        if self.late_pending && time - self.chapter_at > self.asks.late {
            self.late_pending = false;
            if self.guests.len() < 3 {
                eprintln!(
                    "GUEST a second guest joins at {time:.0} s in {}",
                    self.chapter()
                );
                self.join("Late");
            }
        }
        // Late guests have their time, then they go.
        let done: Vec<usize> = self
            .guests
            .iter()
            .enumerate()
            .filter(|(_, g)| {
                g.name == "Late" && self.clock.load(Ordering::Relaxed) - g.born > 14_000_000
            })
            .map(|(i, _)| i)
            .collect();
        for i in done.into_iter().rev() {
            let mut g = self.guests.remove(i);
            self.report(&g, "late");
            g.rt.disconnect();
            for _ in 0..3 {
                g.rt.frame(
                    &mut g.s,
                    &NetInput::default(),
                    STEP,
                    self.clock.load(Ordering::Relaxed),
                );
            }
        }
        if self.asks.dies > 0.0 && !self.died && time > self.asks.dies {
            self.died = true;
            let all: Vec<u8> = if self.asks.dies_all {
                self.guests.iter().filter_map(|g| g.seat).collect()
            } else {
                vec![GUEST.0]
            };
            for seat in all {
                let alive = self
                    .d
                    .session()
                    .player_info(PlayerSlot(seat))
                    .is_some_and(|p| p.alive);
                if alive {
                    eprintln!("GUEST the guest {seat} dies at {time:.0} s");
                    self.d
                        .playing_mut()
                        .session
                        .as_seat(PlayerSlot(seat), |s| s.hurt_by_world(1.0e6));
                }
            }
        }
    }

    /// Go on until nothing new came for `quiet` seconds, or `end`.
    fn watch(&mut self, quiet: f32, end: f32) {
        loop {
            if !self.step() || !self.d.on_level() {
                return;
            }
            if self.d.frames.is_multiple_of(EVERY) {
                self.tend();
                self.look();
            }
            let now = self.time();
            let enemies = self
                .g()
                .alive_puppets()
                .filter(|p| p.present() && p.alignment == ss2_game::entities::Alignment::Evil)
                .count();
            if now > end || (enemies == 0 && now - self.news > quiet) {
                return;
            }
        }
    }

    /// Where a player stands to touch the area `id`.
    fn place_in(&self, id: EntityId) -> Option<Vec3> {
        let (_, area) = self.g().trigger_areas().find(|(a, _)| *a == id)?;
        let world = self.d.session().collision_world();
        let slot = if self.asks.guest_does { 1 } else { 0 };
        let touches = |feet: Vec3| {
            area.touches(&ss2_game::triggers::Toucher::player(
                ss2_game::entities::player_entity_id(slot),
                &ss2_game::player_hull::PlayerHull::standing(feet),
            ))
        };
        let mut best: Option<(f32, Vec3)> = None;
        let mut offer = |at: Vec3| {
            if touches(at) {
                let mut far = at.distance(area.position);
                let node = self
                    .nav
                    .node_at(at)
                    .map(|n| self.nav.mesh().nodes[n].height_at(at.x, at.z));
                if node.is_none_or(|y| (y - at.y).abs() > 0.8) {
                    far += 1000.0;
                }
                if best.is_none_or(|(b, _)| far < b) {
                    best = Some((far, at));
                }
            }
        };
        for i in -4..=4 {
            for k in -4..=4 {
                for up in [0.5, 2.0, 6.0, 15.0] {
                    let side = area.radius.max(1.0) * 0.25;
                    let at = area.position + Vec3::new(i as f32 * side, up, k as f32 * side);
                    if let Some(floor) = floor_under(world, at, up + 15.0) {
                        offer(floor);
                    }
                }
            }
        }
        for node in &self.nav.mesh().nodes {
            let (x, z) = node.center_xz();
            offer(Vec3::new(x, node.height_at(x, z) + 0.05, z));
        }
        Some(best.map_or(area.position, |(_, at)| at))
    }

    /// Do the next thing the scripts wait for; `false` if there is none.
    fn go_on(&mut self) -> bool {
        let feet = self.actor_feet();
        let g = self.g();
        let mut goals: Vec<(f32, EntityId, String)> = Vec::new();
        for (id, event) in g.macros().awaited_events() {
            if self.tried.contains(&(id, event.clone())) {
                continue;
            }
            let of_him = matches!(
                event.as_str(),
                "Activated"
                    | "CustomDetection"
                    | "EnteredArea"
                    | "Entered"
                    | "Picked"
                    | "OnePicked"
                    | "GroupPicked"
                    | "AllPicked"
                    | "Used"
                    | "BeenTaken"
                    | "BeenThrown"
                    | "Destroyed"
                    | "Broken"
                    | "Damaged"
                    | "AllRidersSittingInRide"
                    | "NewRider"
                    | "StartedRiding"
            );
            let alive = g.puppet(id).is_some();
            if !of_him || (alive && event == "Damaged") {
                continue;
            }
            let at = g.entity_position(id).unwrap_or(feet);
            goals.push((at.distance(feet), id, event));
        }
        goals.sort_by(|a, b| {
            (a.0, a.1, &a.2)
                .partial_cmp(&(b.0, b.1, &b.2))
                .expect("finite")
        });
        let Some((far, id, event)) = goals.into_iter().next() else {
            return false;
        };
        eprintln!(
            "GUEST goal t={:.0} {}/{} {event}@{} {far:.0} m off",
            self.time(),
            self.level,
            self.chapter(),
            name_of(self.g(), id)
        );
        let area = self.g().trigger_areas().any(|(a, _)| a == id);
        let seen = format!("{event}@{}", self.g().entity_name(id).unwrap_or("?"));
        self.tried.insert((id, event.clone()));
        let told = self.d.events.len();
        let to = if area {
            self.place_in(id)
        } else {
            let world = self.d.session().collision_world();
            self.g()
                .entity_position(id)
                .and_then(|at| floor_under(world, at + Vec3::Y, 6.0))
        };
        if let Some(to) = to {
            self.actor_to(to);
        }
        for _ in 0..30 {
            if !self.step() || !self.d.on_level() {
                return true;
            }
        }
        if !self.d.events[told..].iter().any(|(_, e)| *e == seen) {
            let event = GameEvent::Named {
                name: event,
                object: Some(id),
            };
            self.d
                .playing_mut()
                .session
                .gameplay_mut()
                .send_event_after(event, 0.0);
        }
        self.news = self.time();
        true
    }

    fn run(&mut self) {
        for name in PACK.iter().take(self.asks.pack.max(1)) {
            self.join(name);
        }
        let most = self.asks.most;
        self.watch(3.0, most);
        while self.d.on_level() && self.time() < most {
            if !self.go_on() {
                let news = self.news;
                let until = self.time() + 12.0;
                self.watch(12.0, until.min(most));
                if !self.d.on_level() || self.news <= news {
                    break;
                }
            }
            self.watch(3.0, most);
        }
        // A last look, with the host standing: where it is quiet.
        if self.d.a.level_end.is_none() {
            for _ in 0..180 {
                if !self.step() {
                    break;
                }
                if self.d.frames.is_multiple_of(EVERY) {
                    self.look();
                }
            }
        }
        // The level is over on the host: the statistics are on its screen, and the guests hear which level is next.
        if self.d.a.level_end.is_some() {
            self.at_the_end();
        }
        // What the host says the level's end is.
        let exit = self.g().activated_level_exit().map(str::to_owned);
        eprintln!(
            "GUEST run ended at {:.0} s: on the level {}, exit {:?}, chapters {:?}",
            self.time(),
            self.d.on_level(),
            exit,
            self.chapters
        );
        for i in 0..self.guests.len() {
            let g = &self.guests[i];
            self.report(g, "run");
        }
        let mut sent = self.sent.clone();
        eprintln!(
            "GUEST SENT {}: kB a second out of the host, {}",
            self.level,
            spread_of(&mut sent)
        );
        for (n, c) in &mut self.costs {
            eprintln!(
                "GUEST COST {} with {n} guests: frame us {}; snapshots to all guests us {}; game step per tick us {}",
                self.level,
                spread_of(&mut c.frames),
                spread_of(&mut c.sends),
                spread_of(&mut c.steps)
            );
        }
        self.spread("end");
    }

    /// The host reads its statistics for three seconds, as a player does; the guests go on.
    fn at_the_end(&mut self) {
        let exit = self.g().activated_level_exit().map(str::to_owned);
        let time = self.time();
        for i in 0..180u64 {
            let now = self.clock.fetch_add(FRAME_US, Ordering::Relaxed) + FRAME_US;
            let _ = self.d.a.frame(&FrameInfo {
                index: self.d.frames + i + 1,
                delta: std::time::Duration::from_nanos(16_666_667),
            });
            if let Some(p) = self.d.playing() {
                for g in &mut self.guests {
                    g.frame(now, &p.session, &self.host_moved, time);
                }
            }
            if i % 30 == 29 {
                self.look();
            }
        }
        let told: Vec<_> = self
            .guests
            .iter()
            .map(|g| {
                let p = g.s.gameplay().replica_capture().progress;
                (g.name, p.level_exit, g.exit_event.clone())
            })
            .collect();
        eprintln!(
            "GUEST the level ends: the host says {exit:?}; the guests were told (snapshot, event) {told:?}"
        );
    }

    /// Tell what lasted.
    fn report(&self, g: &Guest, what: &str) {
        for (least, most) in [(0, 5), (6, 15), (16, 40), (41, 80), (81, u32::MAX)] {
            let with = |c: &&(u32, u32)| (least..=most).contains(&c.1);
            let mut took: Vec<u32> = g.cost.iter().filter(with).map(|c| c.0).collect();
            if !took.is_empty() {
                eprintln!(
                    "GUEST OWN COST {} {} with {least} to {most} characters: frame us {}",
                    self.level,
                    g.name,
                    spread_of(&mut took)
                );
            }
        }
        let mut open: Vec<(&String, &Open)> = g
            .ledger
            .open
            .iter()
            .filter(|(_, o)| o.last - o.first >= PERSIST)
            .collect();
        open.extend(g.ledger.over.iter().map(|(k, o)| (k, o)));
        open.sort_by(|a, b| a.1.first.total_cmp(&b.1.first));
        let joined = g
            .first
            .map(|f| format!("{:.2} s", (f - g.born) as f32 / 1e6))
            .unwrap_or_else(|| "NEVER".into());
        eprintln!(
            "GUEST {} {} {} ({}): joined after {joined}, seat {:?}, {} lasting differences, {} brief; jumps {} ({} the host's own), worst {:?}; most {} B/s, {} ms behind at most; {} lines said; the host had {} alive at most",
            self.level,
            g.name,
            what,
            if self.asks.guest_does {
                "guest acts"
            } else {
                "host acts"
            },
            g.seat,
            open.len(),
            g.ledger.brief.values().map(|b| b.0).sum::<u32>(),
            g.moves.jumps,
            g.moves.host_did,
            g.moves.worst.1,
            g.bytes,
            g.delay / 1000,
            g.said,
            self.peak,
        );
        eprintln!(
            "GUEST DRAWN {} {} {what}: {} jumps over 1 m in what is drawn (1 to 1.5 m, 1.5 to 2, 2 to 3, over 3): {:?}; the host's player {} jumps, biggest {:.1} m",
            self.level,
            g.name,
            g.moves.drawn_sizes.iter().sum::<u32>(),
            g.moves.drawn_sizes,
            g.moves.player_jumps,
            g.moves.player_worst
        );
        eprintln!(
            "GUEST SLEW {} {} {what}: the render clock was at most {} ms behind and {} ms ahead of the time found afresh, {:.1} ms off on average over {} frames",
            self.level,
            g.name,
            g.moves.backlog_max.0 / 1000,
            -g.moves.backlog_max.1 / 1000,
            g.moves.backlog_sum.0 as f64 / g.moves.backlog_sum.1.max(1) as f64 / 1000.0,
            g.moves.backlog_sum.1
        );
        for (cause, (n, biggest, example)) in &g.moves.causes {
            eprintln!(
                "GUEST JUMPCAUSE {} {} {what}: {n}x {cause}; biggest {biggest:.1} m ({example})",
                self.level, g.name
            );
        }
        let slid: Vec<String> = g
            .moves
            .slides
            .iter()
            .filter(|(_, s)| **s > 1.0)
            .map(|(k, s)| format!("{k} {s:.0} s"))
            .collect();
        let brief: Vec<String> = g
            .ledger
            .brief
            .iter()
            .map(|(k, (n, longest))| format!("{k} {n}x (longest {longest:.1} s)"))
            .collect();
        let mut rate = g.rate.clone();
        eprintln!(
            "GUEST RATE {} {} {what}: kB a second to him, {}",
            self.level,
            g.name,
            spread_of(&mut rate)
        );
        let prediction = g.s.prediction_stats();
        eprintln!(
            "GUEST MOVES {} {} {what}: his own body moved at most {:.2} m in a frame; prediction {prediction:?}; slid {slid:?}; built in {:.1} s",
            self.level,
            g.name,
            g.moves.own,
            g.built.as_secs_f32()
        );
        let st = g.rt.link().endpoint().stats();
        eprintln!(
            "GUEST LINK {} {} {what}: {} whole and {} delta snapshots, {} deltas thrown away, loss {:?} permille, rtt {:?} us, jitter {} us",
            self.level,
            g.name,
            st.full_snapshots,
            st.delta_snapshots,
            st.dropped_deltas,
            st.loss_permille,
            st.rtt_us,
            st.snapshot_jitter_us
        );
        let mut late: Vec<f32> = g.arrived.iter().map(|(s, _)| *s).collect();
        late.sort_by(f32::total_cmp);
        let at = |q: f32| {
            late.get(((late.len() as f32 * q) as usize).min(late.len().saturating_sub(1)))
                .copied()
                .unwrap_or(0.0)
        };
        let worst = g.arrived.iter().max_by(|a, b| a.0.total_cmp(&b.0));
        let lost = g.never_came.iter().max_by(|a, b| a.0.total_cmp(&b.0));
        eprintln!(
            "GUEST ARRIVE {} {} {what}: {} things came to him after being missed (median {:.1} s, 95 % within {:.1} s, worst {:?}); {} went before they came (longest {:?}); {} still on the way",
            self.level,
            g.name,
            late.len(),
            at(0.5),
            at(0.95),
            worst,
            g.never_came.len(),
            lost,
            g.waiting.len()
        );
        // T08-118: what a player feels is a thing that is late while he is near it.
        for limit in [60.0_f32, 150.0] {
            let mut near: Vec<f32> = g
                .arrived_near
                .iter()
                .filter(|(_, c)| *c < limit)
                .map(|(s, _)| *s)
                .collect();
            near.sort_by(f32::total_cmp);
            eprintln!(
                "GUEST ARRIVE NEAR {} {} {what}: of the late things {} came while a player was within {limit:.0} m of them (median {:.1} s, worst {:.1} s, {} of them later than 3 s)",
                self.level,
                g.name,
                near.len(),
                near.get(near.len() / 2).copied().unwrap_or(0.0),
                near.last().copied().unwrap_or(0.0),
                near.iter().filter(|s| **s > 3.0).count()
            );
        }
        eprintln!("GUEST BRIEF {} {} {what}: {brief:?}", self.level, g.name);
        for (kind, (key, at, text)) in &g.ledger.example {
            let text: String = text.chars().take(200).collect();
            eprintln!(
                "GUEST BRIEF EXAMPLE {} {} {what} t={at:.0} {key}: {text}",
                self.level, g.name
            );
            let _ = kind;
        }
        let mut per: BTreeMap<String, u32> = BTreeMap::new();
        for (key, o) in &open {
            *per.entry(kind_of(key)).or_default() += 1;
            let shown = per[&kind_of(key)];
            if shown <= 6 || self.asks.all {
                eprintln!(
                    "GUEST DIFF {}/{} {} t={:.0}..{:.0}{} {key}: {}",
                    self.level,
                    g.name,
                    what,
                    o.first,
                    o.last,
                    if g.ledger.open.contains_key(*key) {
                        " (to the end)"
                    } else {
                        ""
                    },
                    o.text
                );
            }
        }
        for (kind, n) in &per {
            eprintln!("GUEST KIND {} {} {what} {kind}: {n}", self.level, g.name);
        }
    }
}

/// T08-122: the phone's link loses 5 % of the packets, in bursts of five on average (not one here and one there).
#[test]
fn the_phone_link_loses_five_in_a_hundred_in_bursts() {
    let mut link = Gilbert::new(7);
    let (mut lost, mut bursts) = (0u32, 0u32);
    let mut before = false;
    let total = 400_000u32;
    for _ in 0..total {
        let now = link.lost();
        lost += u32::from(now);
        bursts += u32::from(now && !before);
        before = now;
    }
    let share = f64::from(lost) / f64::from(total);
    let length = f64::from(lost) / f64::from(bursts.max(1));
    assert!((0.04..0.06).contains(&share), "{share} of the packets lost");
    assert!(
        (4.0..6.0).contains(&length),
        "bursts of {length} on average"
    );
    // And the link of a name: only `phone` has bursts, and its delays are a phone's.
    assert!(bursts_by("phone") && !bursts_by("bad") && !bursts_by(""));
    assert_eq!(link_by("phone").latency_us, 150_000);
    assert_eq!(link_by("phone").jitter_us, 60_000);
}

/// `SS2_GUEST_LEVEL` names levels (commas) or `all`; `SS2_GUEST_PART=i/n` takes every n-th. `SS2_GUEST_LINK` is `clean` or
/// `bad`; `SS2_GUEST_DOES` is `host` or `guest`; `SS2_GUEST_MOST` the seconds of play of one start; `SS2_GUEST_LATE` the
/// seconds into a chapter at which a second guest joins; `SS2_GUEST_DIES` the second at which the guest dies;
/// `SS2_GUEST_CHAPTER` starts at that chapter only; `SS2_GUEST_ALL` tells every difference.
#[test]
fn the_guest_meets_what_the_host_meets() {
    let (Ok(dir), Ok(asked)) = (
        ss2_testkit::game_data_dir(),
        std::env::var("SS2_GUEST_LEVEL"),
    ) else {
        eprintln!("skipped: no game data, or no level asked for");
        return;
    };
    ss2_core::logging::init_for_tests();
    let number = |key: &str, or: f32| {
        let given = std::env::var(key).ok();
        given.and_then(|v| v.parse().ok()).unwrap_or(or)
    };
    // T08-119: the most players a host takes (2 to 8): a pack of up to seven guests needs eight.
    if let Ok(n) = std::env::var("SS2_GUEST_MAXP")
        && let Ok(n) = n.parse::<u8>()
    {
        crate::coop_net::set_max_players(n);
    }
    let word = std::env::var("SS2_GUEST_LINK").unwrap_or_default();
    let link = link_by(&word);
    let asks = Arc::new(Asks {
        link,
        bursts: bursts_by(&word),
        guest_does: std::env::var("SS2_GUEST_DOES").is_ok_and(|v| v == "guest"),
        most: number("SS2_GUEST_MOST", 600.0),
        late: number("SS2_GUEST_LATE", 12.0),
        dies: number("SS2_GUEST_DIES", 0.0),
        all: std::env::var_os("SS2_GUEST_ALL").is_some(),
        lives: number("SS2_GUEST_LIVES", 6.0),
        pack: number("SS2_GUEST_PACK", 1.0) as usize,
        dies_all: std::env::var_os("SS2_GUEST_DIES_ALL").is_some(),
        bad_last: std::env::var_os("SS2_GUEST_BAD_LAST").is_some(),
    });
    let only = std::env::var("SS2_GUEST_CHAPTER").ok();
    for level in super::sweep::asked_levels(&dir, &asked, "SS2_GUEST_PART") {
        let began = Instant::now();
        let mut done: BTreeSet<String> = BTreeSet::new();
        let mut starts: Vec<Option<String>> = vec![only.clone()];
        while let Some(chapter) = starts.pop() {
            if chapter.as_ref().is_some_and(|c| done.contains(c)) {
                continue;
            }
            eprintln!("GUEST ==== {level} from {chapter:?}");
            let Some(mut run) = Run::start(&level, chapter.as_deref(), asks.clone()) else {
                break;
            };
            let g = run.d.session().gameplay();
            let chain: Vec<String> = g
                .chapter_chain()
                .into_iter()
                .filter_map(|id| g.entity_name(id).map(str::to_owned))
                .collect();
            run.run();
            done.extend(chapter);
            done.append(&mut run.chapters);
            if only.is_none() && starts.is_empty() {
                starts = chain
                    .into_iter()
                    .rev()
                    .filter(|c| !done.contains(c))
                    .map(Some)
                    .collect();
            }
        }
        eprintln!(
            "GUEST DONE {level} in {:.0} s",
            began.elapsed().as_secs_f32()
        );
    }
}
