//! Co-op replication (T08-036): a host session writes its world as bytes, a replica session reads
//! them back, so what the client sees is what the host decided.
//!
//! **Model** (see [`crate::coop`]). The host runs the game. A client runs the same
//! [`PlaySession`] as a *replica* ([`CoopReplica::become_replica`]): [`PlaySession::update`] then
//! moves only the local player (the walker, the view) and leaves the AI, the spawners, the
//! scripts, the damage, the pickups, the doors and the level's progress to the host. The host's
//! state arrives as a snapshot and is written over the replica's world
//! ([`apply_snapshot`]), so the readers of `ss2-app` (draw, sound, HUD) read the replica exactly as
//! they read a normal session.
//!
//! **The bytes** ([`encode_snapshot`]). A whole state, never a delta: the network layer deltas the
//! bytes against the last one the client acknowledged. So the layout is kept steady from one tick
//! to the next: every section is ordered by entity id, every record has a fixed size, numbers are
//! quantized (positions to 1/64 m, angles to 16 bits), nothing is compressed. What cannot be of
//! fixed size (a puppet's movement-animation state, the doors' and movers' records, the flying
//! projectiles, the corpses) is placed after all the fixed sections, each as a length-prefixed
//! blob, so that one changing size moves nothing before it.
//!
//! ```text
//! u8 version | u8 viewer | u8 players | players * PLAYER (41 bytes)
//! PROGRESS (fixed) | u16 n | n * PUPPET (64) | u16 n | n * BODY (55) items | u16 n | n * BODY props
//! u16 n | n * (u64 id, u16 phase) | blobs: puppet animation (per puppet), doors, movers,
//! projectiles, corpses, level exit
//! ```
//!
//! **Players.** Every seated player is sent (slot, vitals, position, view, weapon in hand). A
//! replica seats whoever the host seats, keeps what it was sent ([`PlaySession::
//! replica_players`]); the local player is predicted and reconciled with the host's word
//! (rewind and replay of unacknowledged inputs, [`super::coop_predict`], T08-042); the other
//! players and the puppets are drawn between snapshots.
//!
//! **Not yet:** the one-shot events beyond [`NetEvent`]'s two (T08-037), per-viewer interest filtering, the hulls of moved props
//! and doors on the replica.

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_sim::EntityId;

use super::PlaySession;
use crate::coop::{CoopReplica, NetInput, PlayerSlot};
use crate::entities::replica::{BodyNet, PuppetNet, WorldNet};
use crate::mechanisms::{DoorRuntime, MoverRuntime};
use crate::puppet_anim::AnimIntent;

/// The first byte of every snapshot; a snapshot of another version is ignored.
pub const VERSION: u8 = 1;

/// Positions are sent in units of this many metres.
pub const POSITION_UNIT: f32 = 1.0 / 64.0;

/// The old stand-in distance of the local player's correction. **Unused** since T08-042
/// (`coop_predict` replaces it); kept so nothing that names it breaks.
pub const RECONCILE_DISTANCE: f32 = 0.75;

/// The most entries of one section a snapshot may claim (a defence against broken bytes).
const MAX_SECTION: usize = 20_000;

/// What a replica session keeps of being one.
#[derive(Debug, Default)]
pub struct ReplicaState {
    pub(super) local: PlayerSlot,
    /// The local player's prediction history and correction (T08-042).
    pub(super) predict: super::coop_predict::Prediction,
    /// The remote entities' interpolators (T08-042).
    pub(super) remote: super::coop_predict::RemoteWorld,
    players: Vec<PlayerNet>,
    last_tick: u32,
    acked_input_tick: u32,
    applied: u32,
    refused: u32,
    messages: Vec<String>,
    sounds: Vec<(String, Vec3)>,
}

/// One player as the host sent them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerNet {
    /// The seat.
    pub slot: PlayerSlot,
    /// Whether the player lives.
    pub alive: bool,
    /// The weapon in hand, when the app has said ([`PlaySession::set_held_weapon`]).
    pub weapon: Option<u16>,
    /// Where the feet are.
    pub feet: Vec3,
    /// View turn, radians.
    pub yaw: f32,
    /// View pitch, radians.
    pub pitch: f32,
    /// Health.
    pub health: f32,
    /// Armour.
    pub armor: f32,
    /// How fast the body moves, metres per second (T08-042: the client compares it with its own
    /// prediction).
    pub velocity: Vec3,
    /// Whether the body stands on ground (T08-042).
    pub grounded: bool,
    /// Whether the body is crouched (T08-042).
    pub crouched: bool,
}

/// One-shot things the host tells every client once. **Stub** of T08-037: the enum and two
/// events.
#[derive(Clone, Debug, PartialEq)]
pub enum NetEvent {
    /// A line for the message area.
    Message(String),
    /// A sound at a place, by the name of its file.
    Sound {
        /// The sound file.
        name: String,
        /// Where it is heard.
        at: Vec3,
    },
}

impl NetEvent {
    fn encode(&self) -> Vec<u8> {
        let mut w = Writer::default();
        match self {
            Self::Message(text) => {
                w.u8(1);
                w.string(text);
            }
            Self::Sound { name, at } => {
                w.u8(2);
                w.string(name);
                w.pos(*at);
            }
        }
        w.0
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let mut r = Reader::new(bytes);
        match r.u8()? {
            1 => Some(Self::Message(r.string()?)),
            2 => Some(Self::Sound {
                name: r.string()?,
                at: r.pos()?,
            }),
            _ => None,
        }
    }
}

// ---- the host side ---------------------------------------------------------------------------

/// Queues `event` for every client; [`take_events`] hands it out.
pub fn queue_event(session: &mut PlaySession, event: &NetEvent) {
    session.coop_events.push(event.encode());
}

/// The one-shot events since the last call, in order, each as bytes.
pub fn take_events(session: &mut PlaySession) -> Vec<Vec<u8>> {
    std::mem::take(&mut session.coop_events)
}

/// The host's world as `viewer` needs it, whole. Every viewer gets the same world today.
#[must_use]
pub fn encode_snapshot(session: &PlaySession, viewer: PlayerSlot) -> Vec<u8> {
    let net = session.gameplay().replica_capture();
    let players: Vec<PlayerNet> = session
        .seated()
        .into_iter()
        .filter_map(|slot| session.player_net(slot))
        .collect();
    let projectiles = session.projectiles().replicate();
    let mut w = Writer::default();
    w.u8(VERSION);
    w.u8(viewer.0);
    w.u8(players.len() as u8);
    for p in &players {
        w.player(p);
    }
    // Progress.
    let stats = session.stats();
    w.u32(stats.kills);
    w.i64(stats.score);
    w.u32((stats.time.max(0.0) * 1000.0) as u32);
    w.u64(net.progress.chapter.to_u64());
    w.u8(u8::from(net.progress.counter.is_some()));
    let (a, b) = net.progress.counter.unwrap_or((0, 0));
    w.i32(a);
    w.i32(b);
    w.u8(u8::from(net.progress.timer.is_some()));
    let (left, total) = net.progress.timer.unwrap_or((0.0, 0.0));
    w.u32((left.max(0.0) * 1000.0) as u32);
    w.u32((total.max(0.0) * 1000.0) as u32);
    // Fixed sections.
    w.u16(net.puppets.len().min(MAX_SECTION) as u16);
    for p in net.puppets.iter().take(MAX_SECTION) {
        w.puppet(p);
    }
    for bodies in [&net.items, &net.props] {
        w.u16(bodies.len().min(MAX_SECTION) as u16);
        for b in bodies.iter().take(MAX_SECTION) {
            w.body(b);
        }
    }
    w.u16(net.breakables.len().min(MAX_SECTION) as u16);
    for (id, phase) in net.breakables.iter().take(MAX_SECTION) {
        w.u64(id.to_u64());
        w.u16(*phase);
    }
    // Blobs.
    for p in net.puppets.iter().take(MAX_SECTION) {
        w.blob(&rmp_serde::to_vec(&(p.intent, &p.locomotion)).unwrap_or_default());
    }
    w.blob(&rmp_serde::to_vec(&net.doors).unwrap_or_default());
    w.blob(&rmp_serde::to_vec(&net.movers).unwrap_or_default());
    w.blob(&projectiles);
    w.blob(&rmp_serde::to_vec(&net.corpses).unwrap_or_default());
    w.string(net.progress.level_exit.as_deref().unwrap_or(""));
    w.0
}

// ---- the replica side ------------------------------------------------------------------------

/// Writes the host's state of tick `tick` over the world of `session` (a replica). Bytes that are
/// not a snapshot of this version are ignored and logged; the session is then as it was.
pub fn apply_snapshot(session: &mut PlaySession, tick: u32, acked_input_tick: u32, bytes: &[u8]) {
    let Some(replica) = session.replica.as_mut() else {
        tracing::warn!("T08-036: a snapshot reached a session that is not a replica");
        return;
    };
    if tick < replica.last_tick && replica.applied > 0 {
        // An old snapshot that was overtaken: ignore it.
        return;
    }
    let Some(decoded) = decode_snapshot(bytes) else {
        replica.refused += 1;
        tracing::warn!(
            len = bytes.len(),
            "T08-036: a snapshot could not be read; ignored"
        );
        return;
    };
    replica.last_tick = tick;
    replica.acked_input_tick = acked_input_tick;
    replica.applied += 1;
    let local = replica.local;
    replica.players.clone_from(&decoded.players);
    let (kills, play_time, score) = (decoded.kills, decoded.play_time, decoded.score);
    let missed = session.gameplay_mut().replica_apply(&decoded.world);
    if missed > 0 {
        tracing::debug!(
            missed,
            "T08-036: snapshot entities that could not be placed"
        );
    }
    if !session.projectiles.apply_replicated(&decoded.projectiles) {
        tracing::warn!("T08-036: the projectiles of a snapshot could not be read");
    }
    session.kills = kills;
    session.play_time = play_time;
    let delta = score - session.game_mode.score();
    if delta != 0 {
        session.game_mode.add_score(delta);
    }
    for p in &decoded.players {
        if session.player_name(p.slot).is_none() {
            let name = format!("Player {}", p.slot.0 + 1);
            session.seat_player(p.slot, &name);
        }
        session.set_held_weapon(p.slot, p.weapon);
        session.as_player(p.slot, |s| {
            s.vitals.set_replicated(p.health, p.armor, p.alive);
            // The local player is predicted: reconciled with what the host did with the input
            // it acknowledges (T08-042). The others are placed from the interpolators below.
            if !slot_is_remote(p.slot, local) {
                super::coop_predict::reconcile(s, acked_input_tick, p);
            }
        });
    }
    // T08-042: the others are drawn between snapshots; without a render time, at this one.
    let puppets: Vec<super::coop_predict::PuppetRef> = decoded
        .world
        .puppets
        .iter()
        .map(|p| super::coop_predict::PuppetRef {
            id: p.id,
            position: p.position,
            transform: p.transform,
        })
        .collect();
    session.remote_push(tick, &decoded.players, &puppets);
    session.place_remote();
}

fn slot_is_remote(slot: PlayerSlot, local: PlayerSlot) -> bool {
    slot != local
}

/// Applies one event ([`take_events`]); bytes that are not an event are ignored.
pub fn apply_event(session: &mut PlaySession, bytes: &[u8]) {
    let Some(event) = NetEvent::decode(bytes) else {
        tracing::warn!(
            len = bytes.len(),
            "T08-037: an event could not be read; ignored"
        );
        return;
    };
    let Some(replica) = session.replica.as_mut() else {
        return;
    };
    match event {
        NetEvent::Message(text) => replica.messages.push(text),
        NetEvent::Sound { name, at } => replica.sounds.push((name, at)),
    }
}

struct Decoded {
    players: Vec<PlayerNet>,
    kills: u32,
    score: i64,
    play_time: f32,
    world: WorldNet,
    projectiles: Vec<u8>,
}

fn decode_snapshot(bytes: &[u8]) -> Option<Decoded> {
    let mut r = Reader::new(bytes);
    if r.u8()? != VERSION {
        return None;
    }
    let _viewer = r.u8()?;
    let count = usize::from(r.u8()?);
    let players = (0..count).map(|_| r.player()).collect::<Option<Vec<_>>>()?;
    let kills = r.u32()?;
    let score = r.i64()?;
    let play_time = r.u32()? as f32 / 1000.0;
    let mut world = WorldNet::default();
    world.progress.chapter = EntityId::from_u64(r.u64()?);
    let has_counter = r.u8()? != 0;
    let counter = (r.i32()?, r.i32()?);
    world.progress.counter = has_counter.then_some(counter);
    let has_timer = r.u8()? != 0;
    let timer = (r.u32()? as f32 / 1000.0, r.u32()? as f32 / 1000.0);
    world.progress.timer = has_timer.then_some(timer);
    let n = usize::from(r.u16()?);
    for _ in 0..n {
        world.puppets.push(r.puppet()?);
    }
    for section in 0..2 {
        let n = usize::from(r.u16()?);
        let mut bodies = Vec::with_capacity(n.min(1024));
        for _ in 0..n {
            bodies.push(r.body()?);
        }
        if section == 0 {
            world.items = bodies;
        } else {
            world.props = bodies;
        }
    }
    let n = usize::from(r.u16()?);
    for _ in 0..n {
        world
            .breakables
            .push((EntityId::from_u64(r.u64()?), r.u16()?));
    }
    for p in &mut world.puppets {
        let blob = r.blob()?;
        let (intent, locomotion): (AnimIntent, _) = rmp_serde::from_slice(blob).ok()?;
        p.intent = intent;
        p.locomotion = locomotion;
    }
    world.doors = rmp_serde::from_slice::<Vec<(EntityId, DoorRuntime)>>(r.blob()?).ok()?;
    world.movers = rmp_serde::from_slice::<Vec<(EntityId, MoverRuntime)>>(r.blob()?).ok()?;
    let projectiles = r.blob()?.to_vec();
    world.corpses = rmp_serde::from_slice(r.blob()?).ok()?;
    let exit = r.string()?;
    world.progress.level_exit = (!exit.is_empty()).then_some(exit);
    Some(Decoded {
        players,
        kills,
        score,
        play_time,
        world,
        projectiles,
    })
}

impl PlaySession {
    /// This session's own player as the snapshot sends them.
    fn player_net(&self, slot: PlayerSlot) -> Option<PlayerNet> {
        let i = self.player_info(slot)?;
        Some(PlayerNet {
            slot,
            alive: i.alive,
            weapon: i.held_weapon,
            feet: i.feet,
            yaw: i.yaw,
            pitch: i.pitch,
            health: i.health,
            armor: i.armor,
            velocity: i.velocity,
            grounded: i.grounded,
            crouched: i.crouched,
        })
    }

    /// Whether this session is a co-op replica.
    #[must_use]
    pub fn is_replica(&self) -> bool {
        self.replica.is_some()
    }

    /// The players as the host last sent them (empty before the first snapshot, and on a host).
    #[must_use]
    pub fn replica_players(&self) -> &[PlayerNet] {
        self.replica.as_ref().map_or(&[], |r| r.players.as_slice())
    }

    /// The tick of the last snapshot that was applied, and how many were applied and refused.
    #[must_use]
    pub fn replica_progress(&self) -> (u32, u32, u32) {
        self.replica
            .as_ref()
            .map_or((0, 0, 0), |r| (r.last_tick, r.applied, r.refused))
    }

    /// The host's message lines received since the last call.
    pub fn take_replica_messages(&mut self) -> Vec<String> {
        self.replica
            .as_mut()
            .map(|r| std::mem::take(&mut r.messages))
            .unwrap_or_default()
    }

    /// The host's sounds received since the last call, by file and place.
    pub fn take_replica_sounds(&mut self) -> Vec<(String, Vec3)> {
        self.replica
            .as_mut()
            .map(|r| std::mem::take(&mut r.sounds))
            .unwrap_or_default()
    }
}

impl CoopReplica for PlaySession {
    fn become_replica(&mut self, local: PlayerSlot) {
        self.replica = Some(ReplicaState {
            local,
            ..ReplicaState::default()
        });
        if self.player_name(local).is_none() {
            self.seat_player(local, "Player");
        }
        self.set_local_player(local);
    }

    fn predict(&mut self, tick: u32, input: &NetInput, dt: f32) {
        // The same step the host takes for this input, for the local player alone, remembered so
        // that a snapshot can be reconciled with it (T08-042, `coop_predict`).
        super::coop_predict::predict(self, tick, input, dt);
    }

    fn apply_snapshot(&mut self, tick: u32, acked_input_tick: u32, bytes: &[u8]) {
        apply_snapshot(self, tick, acked_input_tick, bytes);
    }

    fn apply_event(&mut self, bytes: &[u8]) {
        apply_event(self, bytes);
    }
}

// ---- the byte layer --------------------------------------------------------------------------

fn quantize(v: f32) -> i32 {
    (v / POSITION_UNIT).round().clamp(-2.0e9, 2.0e9) as i32
}

fn unquantize(v: i32) -> f32 {
    v as f32 * POSITION_UNIT
}

fn angle_to_u16(radians: f32) -> u16 {
    let turns = radians / std::f32::consts::TAU;
    ((turns - turns.floor()) * 65536.0) as u32 as u16
}

fn angle_from_u16(v: u16) -> f32 {
    let turns = f32::from(v) / 65536.0;
    if turns > 0.5 {
        (turns - 1.0) * std::f32::consts::TAU
    } else {
        turns * std::f32::consts::TAU
    }
}

#[derive(Default)]
struct Writer(Vec<u8>);

impl Writer {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn i16(&mut self, v: i16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn i32(&mut self, v: i32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn i64(&mut self, v: i64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn pos(&mut self, v: Vec3) {
        self.i32(quantize(v.x));
        self.i32(quantize(v.y));
        self.i32(quantize(v.z));
    }
    fn blob(&mut self, bytes: &[u8]) {
        self.u32(bytes.len() as u32);
        self.0.extend_from_slice(bytes);
    }
    fn string(&mut self, text: &str) {
        self.blob(text.as_bytes());
    }
    fn player(&mut self, p: &PlayerNet) {
        self.u8(p.slot.0);
        self.u8(u8::from(p.alive));
        self.u16(p.weapon.unwrap_or(u16::MAX));
        self.pos(p.feet);
        self.u16(angle_to_u16(p.yaw));
        self.u16(angle_to_u16(p.pitch));
        self.f32(p.health);
        self.f32(p.armor);
        self.f32(p.velocity.x);
        self.f32(p.velocity.y);
        self.f32(p.velocity.z);
        self.u8(u8::from(p.grounded) | (u8::from(p.crouched) << 1));
    }
    /// A matrix as its translation, rotation (four 16-bit parts) and scale (three 16-bit).
    fn transform(&mut self, m: &Mat4) {
        let (scale, rotation, translation) = m.to_scale_rotation_translation();
        self.pos(translation);
        let q = rotation.normalize();
        let q = if q.w < 0.0 { -q } else { q };
        for c in [q.x, q.y, q.z, q.w] {
            self.i16((c * 32767.0).round() as i16);
        }
        for c in [scale.x, scale.y, scale.z] {
            self.u16((c * 2048.0).round().clamp(0.0, 65535.0) as u16);
        }
    }
    fn puppet(&mut self, p: &PuppetNet) {
        self.u64(p.id.to_u64());
        self.u64(p.spawner.to_u64());
        self.u32(p.kind);
        self.pos(p.position);
        self.transform(&p.transform);
        self.f32(p.health);
        self.u8(u8::from(p.alive) | (u8::from(p.hidden) << 1));
        self.u8(0);
    }
    fn body(&mut self, b: &BodyNet) {
        self.u64(b.id.to_u64());
        self.u64(b.spawner.to_u64());
        self.pos(b.position);
        self.transform(&b.transform);
        self.u8(u8::from(b.destroyed));
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let out = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(out)
    }
    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.array::<1>()?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.array()?))
    }
    fn i16(&mut self) -> Option<i16> {
        Some(i16::from_le_bytes(self.array()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.array()?))
    }
    fn i32(&mut self) -> Option<i32> {
        Some(i32::from_le_bytes(self.array()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.array()?))
    }
    fn i64(&mut self) -> Option<i64> {
        Some(i64::from_le_bytes(self.array()?))
    }
    fn f32(&mut self) -> Option<f32> {
        let v = f32::from_le_bytes(self.array()?);
        v.is_finite().then_some(v)
    }
    fn pos(&mut self) -> Option<Vec3> {
        Some(Vec3::new(
            unquantize(self.i32()?),
            unquantize(self.i32()?),
            unquantize(self.i32()?),
        ))
    }
    fn blob(&mut self) -> Option<&'a [u8]> {
        let n = self.u32()? as usize;
        self.take(n)
    }
    fn string(&mut self) -> Option<String> {
        String::from_utf8(self.blob()?.to_vec()).ok()
    }
    fn player(&mut self) -> Option<PlayerNet> {
        let slot = PlayerSlot(self.u8()?);
        let alive = self.u8()? != 0;
        let weapon = Some(self.u16()?).filter(|w| *w != u16::MAX);
        let feet = self.pos()?;
        let yaw = angle_from_u16(self.u16()?);
        let pitch = angle_from_u16(self.u16()?);
        let health = self.f32()?;
        let armor = self.f32()?;
        let velocity = Vec3::new(self.f32()?, self.f32()?, self.f32()?);
        let flags = self.u8()?;
        Some(PlayerNet {
            slot,
            alive,
            weapon,
            feet,
            yaw,
            pitch,
            health,
            armor,
            velocity,
            grounded: flags & 1 != 0,
            crouched: flags & 2 != 0,
        })
    }
    fn transform(&mut self) -> Option<Mat4> {
        let translation = self.pos()?;
        let q = Quat::from_xyzw(
            f32::from(self.i16()?) / 32767.0,
            f32::from(self.i16()?) / 32767.0,
            f32::from(self.i16()?) / 32767.0,
            f32::from(self.i16()?) / 32767.0,
        );
        let scale = Vec3::new(
            f32::from(self.u16()?) / 2048.0,
            f32::from(self.u16()?) / 2048.0,
            f32::from(self.u16()?) / 2048.0,
        );
        let q = if q.length_squared() > 1.0e-6 {
            q.normalize()
        } else {
            Quat::IDENTITY
        };
        Some(Mat4::from_scale_rotation_translation(scale, q, translation))
    }
    fn puppet(&mut self) -> Option<PuppetNet> {
        let id = EntityId::from_u64(self.u64()?);
        let spawner = EntityId::from_u64(self.u64()?);
        let kind = self.u32()?;
        let position = self.pos()?;
        let transform = self.transform()?;
        let health = self.f32()?;
        let flags = self.u8()?;
        let _ = self.u8()?;
        Some(PuppetNet {
            id,
            spawner,
            kind,
            position,
            transform,
            health,
            alive: flags & 1 != 0,
            hidden: flags & 2 != 0,
            intent: AnimIntent::default(),
            locomotion: crate::moving_anim::Locomotion::default(),
        })
    }
    fn body(&mut self) -> Option<BodyNet> {
        let id = EntityId::from_u64(self.u64()?);
        let spawner = EntityId::from_u64(self.u64()?);
        let position = self.pos()?;
        let transform = self.transform()?;
        let destroyed = self.u8()? != 0;
        Some(BodyNet {
            id,
            spawner,
            position,
            transform,
            destroyed,
        })
    }
}

#[cfg(test)]
#[path = "coop_replication_tests.rs"]
mod tests;
