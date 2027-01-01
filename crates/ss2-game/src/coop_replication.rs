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
//! u8 version | u8 viewer | u8 partial | u8 players | players * PLAYER
//! PROGRESS (fixed) | u16 n | bitmap | n * PUPPET (64) | u16 n | bitmap | n * BODY (55) items |
//! u16 n | bitmap | n * BODY props
//! u16 n | n * (u64 id, u16 phase) | blobs: puppet animation (per puppet slot), doors, movers, portals, diamond hands, effects, switches, tools of the dead,
//! projectiles, corpses, level exit | (partial) destroyed ids | additions: n * (u8 kind, blob)
//! ```
//!
//! **Additions** (T08-151). What a later version says more stands at the end, each a kind and a blob. A reader passes over
//! a kind it does not know, and the versions up to 0.1.5 do not read past the destroyed ids at all, so an addition needs
//! no new [`VERSION`]. Kind 1: what the characters do (`entities_replica_deeds`).
//!
//! **Players.** Every seated player is sent (slot, vitals, position, view, weapon in hand). A
//! replica seats whoever the host seats, keeps what it was sent ([`PlaySession::
//! replica_players`]); the local player is predicted and reconciled with the host's word
//! (rewind and replay of unacknowledged inputs, [`super::coop_predict`], T08-042); the other
//! players and the puppets are drawn between snapshots.
//!
//! **Events** (T08-037, [`events`]). What is momentary (a sound, an effect, a death, a pickup, a
//! message) goes as [`NetEvent`]s, reliably and in order. A replica turns them into the queues the
//! app already reads, or into [`PlaySession::take_replica_events`].
//!
//! **Relevancy and budget** (T08-051, [`relevancy`]): a viewer's first snapshot is whole (a flag
//! byte after the viewer says whether a snapshot is partial); later ones carry only the puppets,
//! items and props that changed and matter to that viewer within a byte cap, and a destroyed-ids
//! list after the blobs. What is not listed on a partial snapshot stays as it is.
//!
//! **Doors, movers, props and projectiles** (T08-015): their collision follows every snapshot; between two
//! snapshots the doors and movers run on by their own clocks (`entities_replica_mechanisms`), projectiles
//! fly on, and moving props are drawn between two poses.

use std::collections::BTreeMap;

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_sim::EntityId;

use super::PlaySession;
use crate::action_run::ClipPlay;
use crate::coop::{CoopReplica, NetInput, PlayerSlot, TICK_HZ, held};
use crate::entities::replica::{BodyNet, PuppetNet, WorldNet};
use crate::entities::replica_deeds::Deed;
use crate::entities::{GameplayWorld, StaticSoundCommand};
use crate::flames::Flames;
use crate::mechanisms::{DoorRuntime, MoverRuntime};
use crate::puppet_anim::AnimIntent;

/// The first byte of every snapshot; a snapshot of another version is ignored.
///
/// **Bump it with every change of the snapshot layout.** It is part of the number the connect handshake and the LAN
/// reply carry (`ss2-app`'s `coop_net::handshake`), so builds that differ are refused (T08-080). Only ever raise it.
pub const VERSION: u8 = 17;

/// Positions are sent in units of this many metres.
pub const POSITION_UNIT: f32 = 1.0 / 64.0;

/// The old stand-in distance of the local player's correction. **Unused** since T08-042
/// (`coop_predict` replaces it); kept so nothing that names it breaks.
pub const RECONCILE_DISTANCE: f32 = 0.75;

/// The most entries of one section a snapshot may claim (a defence against broken bytes).
const MAX_SECTION: usize = 20_000;
/// The score a snapshot may carry (a larger one is cut; no honest game gets near it).
const MAX_SCORE: i64 = 1 << 40;
/// The fastest a body a snapshot tells of may move, metres per second on each axis.
const MAX_SPEED: f32 = 10_000.0;
/// A snapshot this many ticks before the last one applied is not an overtaken one.
const STALE_TICKS: u32 = 600;

/// What a replica session keeps of being one.
#[derive(Debug, Default)]
pub struct ReplicaState {
    pub(super) local: PlayerSlot,
    /// The local player's prediction history and correction (T08-042).
    pub(super) predict: super::coop_predict::Prediction,
    /// The remote entities' interpolators (T08-042).
    pub(super) remote: super::coop_predict::RemoteWorld,
    players: Vec<PlayerNet>,
    pub(super) last_tick: u32,
    /// The host lets a sprint count in the water (T09-896); one of 0.1.5 or older does not.
    water_sprint: bool,
    /// The players of this server may vote for another level (T10-151).
    level_votes: bool,
    pub(super) acked_input_tick: u32,
    /// Seconds this client has stepped, for what its own view shows of the time (T08-187).
    pub(super) view_clock: f64,
    applied: u32,
    refused: u32,
    events: Vec<NetEvent>,
    events_before_join: u32,
    /// When each other seat last cried out in pain, by the play time (T08-063): a burning player
    /// is hurt every tick but cries once per [`crate::world_sounds::WOUND_GAP`], as in one's own game.
    wound_at: BTreeMap<u8, f32>,
    /// The host's world epoch of the last snapshot applied (T08-057): it grows by one each time
    /// the host makes its world again after a team wipe.
    epoch: u8,
    /// T08-083: another epoch that newer snapshots keep carrying, and how many in a row did.
    stray_epoch: (u8, u8),
    /// T08-169: what differs from the host's list.
    astray: crate::entities::replica_list::Astray,
    /// The names the host told that no body is seated for yet (T08-069).
    names: BTreeMap<u8, String>,
    /// The players of the game as the host last told them (T10-041); `None` until it did.
    team: Option<BTreeMap<u8, String>>,
    /// T08-081: the camera the host last said plays (its id and clip), shown again on a world that was just made.
    camera: Option<(u64, String)>,
    /// The game files the host's events have named so far (T08-161), at most [`MAX_NAMED_FILES`].
    named: std::collections::BTreeSet<String>,
    /// How many shots with a missile this client has predicted (wraps; T08-067).
    pub(super) shots: u8,
    /// Where the local player stood when the host said he was dead (T08-111), for the view of his death.
    pub(super) died_at: Option<Vec3>,
    /// T12-027: the connection came back to a game that was being played: what this session last knew.
    back: Option<CameBack>,
}

/// What a session that already followed the host knew when it was seated again (T12-027).
#[derive(Clone, Copy, Debug)]
struct CameBack {
    /// The host's world epoch: another one since means that its world was made again meanwhile.
    epoch: u8,
    /// Where the local player stood.
    feet: Vec3,
}

/// A player who came back is taken for one put at the chapter's place when he stands this near to it (the seats
/// stand up to 3 m around it), metres.
const AT_THE_CHAPTER: f32 = 5.0;

/// Calls of [`take_events`] (one per host tick) between two sendings of the roster of names.
const ROSTER_EVERY: u32 = 60;

/// T08-083: how many newer snapshots in a row of one other epoch show that the replica's own is wrong (one broken byte
/// that got through), so that it takes theirs instead of ignoring the host until a reconnect.
const STRAY_EPOCH_LIMIT: u8 = 3;

/// The most typed events a replica keeps for the app.
const MAX_REPLICA_EVENTS: usize = 512;

/// T08-161: how many different game files the events of a host may name in one level. What is read of a file is kept (effects,
/// sounds, debris, one entry for a file that is not there too), so a host that makes names up would fill the memory. A level of the
/// game names some hundreds.
const MAX_NAMED_FILES: usize = 4096;
/// T08-161: the longest file or class name taken from a snapshot, bytes.
const MAX_SNAPSHOT_NAME: usize = 1024;

/// The most events a host keeps between two [`take_events`] (a defence against a runtime that
/// never asks).
const MAX_PENDING_EVENTS: usize = 1024;

/// What a host watches to make its events (T08-037).
#[derive(Debug, Default)]
pub struct HostEvents {
    on: bool,
    pending: Vec<NetEvent>,
    puppets: BTreeMap<EntityId, (f32, bool)>,
    players: BTreeMap<u8, (bool, f32)>,
    fire: BTreeMap<u8, f32>,
    /// T08-175: whether the app tells the shots, and the tick of the last one told of each seat.
    shots_told: bool,
    shot_at: BTreeMap<(u8, u16), u32>,
    exit_told: bool,
    /// T09-269: the campaign's end was told.
    end_told: bool,
    /// T08-075: the camera the clients were told plays, and the macro tick its clip began at.
    camera_told: Option<(EntityId, u64)>,
    dropped: usize,
    /// T09-012: the places marked since the app last took them ([`PlaySession::take_pings`]), and the host tick of
    /// each seat's last one.
    pings: Vec<Ping>,
    pinged_at: BTreeMap<u8, u32>,
    /// T10-014b: what was said since the app last took it ([`PlaySession::take_chat`]).
    chat: Vec<(PlayerSlot, String)>,
    /// Calls of [`take_events`] until the names are sent again (T08-069); `0` sends them now.
    roster_in: u32,
    /// T06-015b: whether the clients were ever told of a looping sound, which a later roster turn must take back.
    loops_told: bool,
    /// T08-076: the music state the clients were last told (a change is told at once).
    music_told: Option<crate::music::MusicSync>,
    /// T09-775: the mission the clients were last told.
    mission_told: crate::entities::MissionSync,
    /// T08-113: whether the clients were ever told of a mission, which a later roster turn must take back.
    mission_ever: bool,
    /// T08-077: the script clips each entity was last told with (name and start tick).
    clips_told: BTreeMap<EntityId, Vec<(String, u64)>>,
    /// T08-077: where the next retelling of the clips begins.
    clips_next: Option<EntityId>,
}

/// A place a player marked for the team (T09-012).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ping {
    /// Who.
    pub slot: PlayerSlot,
    /// The place.
    pub at: Vec3,
    /// An enemy stands there.
    pub enemy: bool,
}

/// Ticks between two marks of one player: a held or hammered key is no flood (chosen).
const PING_GAP: u32 = 20;
/// Ticks between two shots told of one player: twelve a second, more than an eye or an ear tells apart (chosen).
const SHOT_GAP: u32 = 5;

/// Whether the sound of `weapon` is one loop while its trigger is held (the minigun, the saw, the beam gun): the guests are
/// told of the trigger, not of its shots.
fn is_held_gun(weapon: u16) -> bool {
    const MINIGUN: u16 = 5;
    [
        MINIGUN,
        crate::circular_saw::CIRCULAR_SAW,
        crate::beam_gun::BEAM_GUN,
    ]
    .contains(&weapon)
}
/// The most things said that are kept for an app that does not take them.
const MAX_CHAT_KEPT: usize = 32;
/// The most marks kept for an app that does not take them.
const MAX_PINGS: usize = 16;

/// The most [`NetEvent::ScriptClips`] of one retelling; what is left over comes with the next.
const RETELL_CLIP_EVENTS: usize = 6;

impl HostEvents {
    /// How many events were dropped by the per-tick cap since the session began.
    #[must_use]
    pub fn dropped(&self) -> usize {
        self.dropped
    }
}

/// What one seat owns, as the host sends it (T08-045): the host seat's inventory is the truth, the
/// client's own is overwritten from it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InventoryNet {
    /// The owned weapons, a bit per weapon index (`0`: the host has not said yet).
    pub owned: u32,
    /// The ammunition, a count per [`crate::weapon_data::AmmoKind`] (hand grenades included).
    pub ammo: [u16; crate::weapon_data::AMMO_KIND_COUNT],
    /// Hundredths of a second left of each power-up, `0` for one that is not active.
    pub power_ups: [u16; crate::items::POWERUP_COUNT],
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
    /// The weapons, ammunition and power-ups the seat has (T08-045).
    pub inventory: InventoryNet,
    /// Puppets this seat's shots killed (T08-055: the scoreboard shows every row's).
    pub kills: u32,
    /// The score those kills were worth.
    pub score: i64,
    /// Times this seat died.
    pub deaths: u32,
    /// The weapon in the left hand of a seat with two (T08-065; one byte on the wire).
    pub left_weapon: Option<u16>,
    /// Lives the seat has left (T09-775; the HUD of its client).
    pub lives: u32,
    /// Whether it has spent them all: dead, it does not come back.
    pub out_of_lives: bool,
    /// Whether his hands are not free for the weapon: a prop is in them, or the fire key that threw it is still
    /// held (T08-091).
    pub hands_busy: bool,
    /// The way he fell when he last died ([`crate::moving_anim::fall_direction`], 0 to 7; T09-783).
    pub fell: u8,
    /// The ride the player sits in (T08-091).
    pub ride: Option<RideNet>,
}
pub use super::rides::{RideNet, RidePhase};

#[path = "coop_events.rs"]
pub mod events;
#[path = "coop_parts.rs"]
pub mod parts;
#[path = "coop_relevancy.rs"]
pub mod relevancy;
pub use events::{
    FIRE_REPEAT, HEAVY_HIT, MAX_CHAT_CHARS, MAX_EVENT_BYTES, MAX_EVENTS_PER_TICK, MAX_NAME_CHARS,
    NetEvent, NetSurface, ReplicaEvent,
};

// ---- the host side ---------------------------------------------------------------------------

/// Queues `event` for every client; [`take_events`] hands it out.
pub fn queue_event(session: &mut PlaySession, event: &NetEvent) {
    session.coop_events.push(event.encode());
}

/// The one-shot events since the last call, in order, each as bytes.
///
/// What the world made since is added first: merged (one event for the same thing at the same
/// place) and capped at [`MAX_EVENTS_PER_TICK`] ([`events::merge_and_cap`]). A session with one
/// seat makes none.
pub fn take_events(session: &mut PlaySession) -> Vec<Vec<u8>> {
    session.coop_collect();
    let pending = std::mem::take(&mut session.coop_host.pending);
    let (made, dropped) = events::merge_and_cap(pending);
    session.coop_host.dropped += dropped;
    let mut out = std::mem::take(&mut session.coop_events);
    out.extend(made);
    // T08-069: the names of the seats, on a change and every couple of seconds (a client that joined late or loaded
    // another level has none of them).
    if session.coop_host.on {
        if session.coop_host.roster_in == 0 {
            session.coop_host.roster_in = ROSTER_EVERY;
            let names = session
                .seated()
                .into_iter()
                .filter_map(|s| Some((s, session.player_name(s)?.to_owned())))
                .collect();
            out.push(NetEvent::Roster(names).encode());
            let looks = session.player_looks.iter();
            let looks = looks.map(|(s, l)| (PlayerSlot(*s), l.clone())).collect();
            out.push(NetEvent::Looks(looks).encode());
            // T08-023b: the host's difficulty, which a client's menus show.
            let level = crate::rules::GameMode::rules(&session.game_mode)
                .difficulty()
                .index();
            out.push(NetEvent::Difficulty(level).encode());
            // T08-076: the music again with the names, for a client that came in since (events before its
            // first snapshot are dropped, so it is never told once only).
            let music = session.gameplay.music_sync();
            session.coop_host.music_told = Some(music.clone());
            out.push(NetEvent::Music(music).encode());
            // T09-775: and the mission, once there is one (an empty one is what a freshly loaded world has). T08-113: and
            // from then on, empty or not: who was cut off as it ended would have it for good.
            let mission = session.gameplay.mission_sync();
            if mission != Default::default() || session.coop_host.mission_ever {
                session.coop_host.mission_ever = true;
                session.coop_host.mission_told = mission.clone();
                out.push(NetEvent::Mission(mission).encode());
            }
            // T06-015b: and the sounds scripts left looping, also when none is left (T08-113: more than once, or who was
            // cut off as the last one stopped would hear it to the level's end).
            let loops = session.gameplay.looping_static_sounds();
            if !loops.is_empty() || session.coop_host.loops_told {
                session.coop_host.loops_told = true;
                let ids = loops
                    .iter()
                    .take(events::MAX_STATIC_LOOPS)
                    .map(|id| id.to_u64())
                    .collect();
                out.push(NetEvent::StaticLoops(ids).encode());
            }
            // T08-081: and the camera that plays (or that none does): a client that was loading or away missed it.
            out.push(session.camera_now().encode());
            // T08-077: and the clips scripts left on static models and characters.
            out.extend(session.retell_clips());
        } else {
            session.coop_host.roster_in -= 1;
        }
    }
    out
}

/// The host's world as `viewer` needs it, whole: every entity, and a replica removes what is
/// absent. This is the join snapshot; [`encode_snapshot_budgeted`] is the steady one.
#[must_use]
pub fn encode_snapshot(session: &PlaySession, viewer: PlayerSlot) -> Vec<u8> {
    let mut net = session.gameplay().replica_capture();
    session.mark_burning(&mut net);
    let players = session_players(session);
    write_snapshot(
        session,
        viewer,
        &net,
        &players,
        None,
        &mut parts::SnapshotParts::default(),
    )
}

/// What the snapshots of one tick have in common whoever they are for (T08-119): the capture of the world, the players,
/// the bytes of every entity and the sections that nobody's choice changes, made once for all the viewers of the tick
/// instead of once for each (and the sections twice for each, as the budget asks what the rest takes).
struct Shared<'a> {
    net: &'a WorldNet,
    players: &'a [PlayerNet],
    fresh: relevancy::Fresh,
    doors: Vec<u8>,
    movers: Vec<u8>,
    portals: Vec<u8>,
    hands: Vec<u8>,
    switches: Vec<u8>,
    tools: Vec<u8>,
    /// The projectiles and the corpses within one reach of the players: the reach they were made for, and the two blobs.
    near: std::cell::OnceCell<(f32, Vec<u8>, Vec<u8>)>,
}

#[cfg(test)]
thread_local! {
    /// How many times the work all viewers share was done on this thread (T08-119, a test counts it).
    pub(crate) static MADE_SHARED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

impl<'a> Shared<'a> {
    fn new(net: &'a WorldNet, players: &'a [PlayerNet]) -> Self {
        #[cfg(test)]
        MADE_SHARED.with(|n| n.set(n.get() + 1));
        let blob = |v: Result<Vec<u8>, rmp_serde::encode::Error>| v.unwrap_or_default();
        Self {
            net,
            players,
            fresh: relevancy::Fresh::of(net),
            doors: blob(rmp_serde::to_vec(&net.doors)),
            movers: blob(rmp_serde::to_vec(&net.movers)),
            portals: blob(rmp_serde::to_vec(&net.portals)),
            hands: blob(rmp_serde::to_vec(&net.hands)),
            switches: blob(rmp_serde::to_vec(&net.switches)),
            tools: blob(rmp_serde::to_vec(&net.body_tools)),
            near: std::cell::OnceCell::new(),
        }
    }

    /// The projectiles in the air and the corpses lying within `reach` of the players, as two blobs.
    fn near_blobs(&self, session: &PlaySession, reach: f32) -> (Vec<u8>, Vec<u8>) {
        let centres: Vec<Vec3> = self.players.iter().map(|p| p.feet).collect();
        let corpses: Vec<_> = self
            .net
            .corpses
            .iter()
            .filter(|c| relevancy::near_any(self.players, c.position, reach))
            .collect();
        (
            session.projectiles().replicate_near(&centres, reach),
            rmp_serde::to_vec(&corpses).unwrap_or_default(),
        )
    }
}

/// The snapshots of one tick for every viewer of `viewers`, in their order, each as [`encode_snapshot_budgeted`] writes
/// it, with what they have in common made once (T08-119).
#[must_use]
pub fn encode_snapshots_budgeted(session: &PlaySession, viewers: &[PlayerSlot]) -> Vec<Vec<u8>> {
    if viewers.is_empty() {
        return Vec::new();
    }
    let mut net = session.gameplay().replica_capture();
    session.mark_burning(&mut net);
    let players = session_players(session);
    let shared = Shared::new(&net, &players);
    viewers
        .iter()
        .map(|viewer| encode_for(session, *viewer, &shared))
        .collect()
}

/// The host's world as `viewer` needs it within the byte budget (T08-051, [`relevancy`]): whole
/// for a viewer's first snapshot, partial afterwards. Per-viewer memory lives in the session.
#[must_use]
pub fn encode_snapshot_budgeted(session: &PlaySession, viewer: PlayerSlot) -> Vec<u8> {
    encode_snapshots_budgeted(session, &[viewer])
        .pop()
        .unwrap_or_default()
}

/// One viewer's snapshot out of what the tick's snapshots have in common.
fn encode_for(session: &PlaySession, viewer: PlayerSlot, shared: &Shared<'_>) -> Vec<u8> {
    let (net, players) = (shared.net, shared.players);
    let mut views = session
        .coop_views
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (cfg, st) = views.viewer(viewer.0);
    if st.lagging(&cfg) {
        // The client stopped confirming: start it over with a whole snapshot, and repeat that until it confirms one (T09-029b:
        // the first whole one is often lost with the link that made the client stop, and the partial ones after it never
        // name what was destroyed meanwhile).
        st.restart();
    }
    if st.is_new() {
        st.begin(net, &shared.fresh);
        let mut parts = parts::SnapshotParts::default();
        let bytes = write_shared(session, viewer, shared, None, &mut parts);
        st.note_bytes(bytes.len());
        st.parts.note(&parts);
        return bytes;
    }
    // T08-081: every snapshot is whole until the client confirms one. A lost first one would otherwise be followed by
    // partial ones only: after the world was made again the client drops those and stayed frozen, and one who joined
    // kept on his screen for good whatever was gone before he came (T08-125).
    if st.unconfirmed() {
        st.repeat_whole(net, &shared.fresh);
        let mut parts = parts::SnapshotParts::default();
        let bytes = write_shared(session, viewer, shared, None, &mut parts);
        st.note_bytes(bytes.len());
        st.parts.note(&parts);
        return bytes;
    }
    let destroyed = st.advance(net);
    // What the rest of the snapshot takes, to know what is left for the entities.
    let bare = relevancy::Selected {
        destroyed: destroyed.clone(),
        reach_m: Some(cfg.reach_m),
        ..relevancy::Selected::default()
    };
    let overhead = write_shared(
        session,
        viewer,
        shared,
        Some(&bare),
        &mut parts::SnapshotParts::default(),
    )
    .len();
    let pool = cfg.cap_bytes.saturating_sub(overhead);
    let picked = st.select(&cfg, net, &shared.fresh, players, pool, destroyed);
    let sel = st.selected(picked, net, &shared.fresh);
    let mut parts = parts::SnapshotParts::default();
    let bytes = write_shared(session, viewer, shared, Some(&sel), &mut parts);
    let present = sel.present_bytes();
    st.note_bytes(overhead + present);
    st.parts.note(&parts);
    bytes
}

fn session_players(session: &PlaySession) -> Vec<PlayerNet> {
    session
        .seated()
        .into_iter()
        .filter_map(|slot| session.player_net(slot))
        .collect()
}

/// Writes a snapshot; `sel` `None` is a whole one. `parts` is told the length of each section (T08-018b); it changes no byte.
fn write_snapshot(
    session: &PlaySession,
    viewer: PlayerSlot,
    net: &WorldNet,
    players: &[PlayerNet],
    sel: Option<&relevancy::Selected<'_>>,
    parts: &mut parts::SnapshotParts,
) -> Vec<u8> {
    write_shared(session, viewer, &Shared::new(net, players), sel, parts)
}

/// [`write_snapshot`] with what the tick's snapshots have in common already made.
fn write_shared(
    session: &PlaySession,
    viewer: PlayerSlot,
    shared: &Shared<'_>,
    sel: Option<&relevancy::Selected<'_>>,
    parts: &mut parts::SnapshotParts,
) -> Vec<u8> {
    use parts::Part;
    let (net, players) = (shared.net, shared.players);
    let projectiles = if sel.is_some() {
        Vec::new()
    } else {
        session.projectiles().replicate()
    };
    let mut w = Writer::default();
    w.u8(VERSION);
    w.u8(session.world_epoch);
    w.u8(viewer.0);
    w.u8(u8::from(sel.is_some()));
    w.u8(players.len() as u8);
    for p in players {
        w.player(p);
    }
    parts.close(Part::Players, w.0.len());
    // Progress.
    let stats = session.stats();
    w.u32(stats.kills);
    w.i64(stats.score);
    w.u32((stats.time.max(0.0) * 1000.0) as u32);
    // T08-076: the secrets found so far (the level's own total is the same on every machine).
    w.u32(session.gameplay().secrets_found());
    w.u64(net.progress.chapter.to_u64());
    w.u8(u8::from(net.progress.counter.is_some()));
    let (a, b) = net.progress.counter.unwrap_or((0, 0));
    w.i32(a);
    w.i32(b);
    w.u8(u8::from(net.progress.timer.is_some()));
    let (left, total) = net.progress.timer.unwrap_or((0.0, 0.0));
    w.u32((left.max(0.0) * 1000.0) as u32);
    w.u32((total.max(0.0) * 1000.0) as u32);
    parts.close(Part::Progress, w.0.len());
    // Fixed sections: one slot per entity, by id; a partial snapshot says which are present.
    fn whole_slots(records: &[(Vec<u8>, Vec<u8>)]) -> Vec<relevancy::Slot<'_>> {
        records
            .iter()
            .take(MAX_SECTION)
            .map(|(record, blob)| relevancy::Slot {
                present: true,
                record,
                blob,
            })
            .collect()
    }
    let owned;
    let (pslots, islots, rslots): (
        &[relevancy::Slot<'_>],
        &[relevancy::Slot<'_>],
        &[relevancy::Slot<'_>],
    ) = match sel {
        Some(s) => (&s.puppets, &s.items, &s.props),
        None => {
            owned = (
                whole_slots(&shared.fresh.puppets),
                whole_slots(&shared.fresh.items),
                whole_slots(&shared.fresh.props),
            );
            (&owned.0, &owned.1, &owned.2)
        }
    };
    for (slots, part) in [
        (pslots, Part::Puppets),
        (islots, Part::Items),
        (rslots, Part::Props),
    ] {
        w.slots(slots);
        parts.close(part, w.0.len());
    }
    w.u16(net.breakables.len().min(MAX_SECTION) as u16);
    for (id, phase) in net.breakables.iter().take(MAX_SECTION) {
        w.u64(id.to_u64());
        w.u16(*phase);
    }
    parts.close(Part::Breakables, w.0.len());
    // Blobs.
    for slot in pslots {
        w.blob(slot.blob);
    }
    parts.close(Part::PuppetAnims, w.0.len());
    w.blob(&shared.doors);
    parts.close(Part::Doors, w.0.len());
    w.blob(&shared.movers);
    parts.close(Part::Movers, w.0.len());
    w.blob(&shared.portals);
    parts.close(Part::Portals, w.0.len());
    w.blob(&shared.hands);
    parts.close(Part::Hands, w.0.len());
    w.blob(&net.effects);
    parts.close(Part::Effects, w.0.len());
    w.blob(&shared.switches);
    parts.close(Part::Switches, w.0.len());
    w.blob(&shared.tools);
    parts.close(Part::Tools, w.0.len());
    match sel.and_then(|s| s.reach_m) {
        Some(reach) => {
            let owned;
            let cached = shared.near.get_or_init(|| {
                let (projectiles, corpses) = shared.near_blobs(session, reach);
                (reach, projectiles, corpses)
            });
            let (projectiles, corpses) = if cached.0 == reach {
                (&cached.1, &cached.2)
            } else {
                owned = shared.near_blobs(session, reach);
                (&owned.0, &owned.1)
            };
            w.blob(projectiles);
            parts.close(Part::Projectiles, w.0.len());
            w.blob(corpses);
        }
        None => {
            w.blob(&projectiles);
            parts.close(Part::Projectiles, w.0.len());
            w.blob(&rmp_serde::to_vec(&net.corpses).unwrap_or_default());
        }
    }
    parts.close(Part::Corpses, w.0.len());
    w.string(net.progress.level_exit.as_deref().unwrap_or(""));
    // Destroyed ids (partial snapshots only), after everything else so a death moves nothing.
    let gone = sel.map_or(&[][..], |s| s.destroyed.as_slice());
    w.u16(gone.len().min(MAX_SECTION) as u16);
    for id in gone.iter().take(MAX_SECTION) {
        w.u64(id.to_u64());
    }
    // T08-151: the additions; those far away do nothing that a player sees, as with the corpses.
    let reach = sel.and_then(|s| s.reach_m);
    let deeds: Vec<_> = (net.deeds.iter().flatten())
        .filter(|(_, d)| reach.is_none_or(|r| relevancy::near_any(players, d.at, r)))
        .collect();
    w.u8(ADDED_DEEDS);
    w.blob(&deeds_blob(&deeds, session.net_tick()));
    // T08-174: nothing at all where no script set anybody's health.
    if !net.full_health.is_empty() {
        let mut full = Writer::default();
        for (id, health) in net.full_health.iter().take(MAX_SECTION) {
            full.u64(id.to_u64());
            full.f32(*health);
        }
        w.u8(ADDED_FULL_HEALTH);
        w.blob(&full.0);
    }
    // T08-176: nothing with the rules a guest takes for granted (which a host of this version has not: T09-896).
    let rules = HostRules::of(session);
    if rules != HostRules::default() {
        let mut all = Writer::default();
        let bits = [
            rules.infinite_ammo,
            rules.no_lives,
            rules.water_sprint,
            rules.level_votes,
        ];
        all.u8((0..).zip(bits).map(|(at, on)| u8::from(on) << at).sum());
        all.u32(rules.enemies.unsigned_abs());
        w.u8(ADDED_RULES);
        w.blob(&all.0);
    }
    parts.close(Part::Tail, w.0.len());
    w.0
}

/// The kind of the addition that says what the characters do (T08-151).
const ADDED_DEEDS: u8 = 1;

/// The kind of the addition with the full health of the characters whose health a script set (T08-174): the id and the
/// health of each.
const ADDED_FULL_HEALTH: u8 = 2;

/// The kind of the addition with the host's rules that a guest's screen needs (T08-176): a byte (bit 0 infinite ammunition,
/// bit 1 no lives are counted, bit 2 a sprint counts in the water, T09-896, bit 3 the players may vote for a level, T10-151) and a `u32`, how many times over the enemies come. Left out: as without any rule set.
const ADDED_RULES: u8 = 3;

/// The rules of the host's session that a guest shows or counts by (T08-176).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HostRules {
    infinite_ammo: bool,
    no_lives: bool,
    /// This host knows [`held::SPRINTS_IN_WATER`].
    water_sprint: bool,
    level_votes: bool,
    enemies: i32,
}

impl Default for HostRules {
    fn default() -> Self {
        Self {
            infinite_ammo: false,
            no_lives: false,
            water_sprint: false,
            level_votes: false,
            enemies: 1,
        }
    }
}

impl HostRules {
    fn of(session: &PlaySession) -> Self {
        let rules = crate::rules::GameMode::rules(&session.game_mode);
        Self {
            infinite_ammo: rules.infinite_ammo(),
            no_lives: !rules.use_lives(),
            water_sprint: session.sprints_in_water(),
            level_votes: session.level_votes(),
            enemies: session.enemy_multiplier(),
        }
    }

    fn read(blob: &[u8]) -> Option<Self> {
        let mut r = Reader::new(blob);
        let bits = r.u8()?;
        Some(Self {
            infinite_ammo: bits & 1 != 0,
            no_lives: bits & 2 != 0,
            water_sprint: bits & 4 != 0,
            level_votes: bits & 8 != 0,
            // The most that the host's own options give is far below.
            enemies: r.u32()?.clamp(1, 1000) as i32,
        })
    }

    /// The guest's session `s` goes by them.
    fn follow(self, s: &mut PlaySession) {
        if Self::of(s) == self {
            return;
        }
        if let Some(replica) = &mut s.replica {
            replica.water_sprint = self.water_sprint;
            replica.level_votes = self.level_votes;
        }
        let rules = s.game_mode.rules_mut();
        rules.set_toggles(crate::rules::GameRuleToggles {
            infinite_ammo: self.infinite_ammo,
            use_lives: !self.no_lives,
            enemy_multiplier: self.enemies,
            // The host has counted the players in.
            enemy_multiplier_per_player: -1,
            ..*rules.toggles()
        });
        s.push_session_rules();
    }
}

/// Reads the addition of the full health.
fn read_full_health(blob: &[u8]) -> Option<Vec<(EntityId, f32)>> {
    let mut r = Reader::new(blob);
    let mut all = Vec::new();
    while r.at < blob.len() {
        let id = EntityId::from_u64(r.u64()?);
        all.push((id, r.f32().filter(|h| h.is_finite() && *h >= 0.0)?));
    }
    Some(all)
}

/// The host's tick `now`, then for each character its id, the tick its clip began, the last eight bits of which start of
/// it this is, bit 0 "looping" and bit 1 "snap", its speed, and its name. Nothing at all when nobody does anything.
fn deeds_blob(deeds: &[&(EntityId, Deed)], now: u32) -> Vec<u8> {
    let mut w = Writer::default();
    if deeds.is_empty() {
        return w.0;
    }
    w.u32(now);
    for (id, deed) in deeds.iter().take(MAX_SECTION) {
        let Ok(length) = u8::try_from(deed.clip.len()) else {
            continue;
        };
        let ticks = (deed.seconds.max(0.0) * TICK_HZ as f32).round() as u32;
        w.u64(id.to_u64());
        w.u32(now.wrapping_sub(ticks));
        w.u8(deed.play.serial as u8);
        w.u8(u8::from(deed.play.looping) | u8::from(deed.play.snap) << 1);
        w.f32(deed.play.speed);
        w.u8(length);
        w.0.extend_from_slice(deed.clip.as_bytes());
    }
    w.0
}

/// Reads what [`deeds_blob`] wrote.
fn read_deeds(blob: &[u8]) -> Option<Vec<(EntityId, Deed)>> {
    let mut deeds = Vec::new();
    if blob.is_empty() {
        return Some(deeds);
    }
    let mut r = Reader::new(blob);
    let now = r.u32()?;
    while r.at < blob.len() {
        let id = EntityId::from_u64(r.u64()?);
        let ticks = now.wrapping_sub(r.u32()?);
        let serial = u64::from(r.u8()?);
        let flags = r.u8()?;
        let speed = r.f32().filter(|s| s.is_finite())?;
        let length = usize::from(r.u8()?);
        let clip = std::str::from_utf8(r.take(length)?).ok()?.to_owned();
        let play = ClipPlay {
            serial,
            speed,
            looping: flags & 1 != 0,
            snap: flags & 2 != 0,
        };
        deeds.push((
            id,
            Deed {
                at: Vec3::ZERO,
                clip,
                play,
                seconds: ticks as f32 / TICK_HZ as f32,
            },
        ));
    }
    Some(deeds)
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
        if replica.last_tick - tick < STALE_TICKS {
            // An old snapshot that was overtaken: ignore it.
            return;
        }
        // So far back only the transport's recovery from a broken tick goes: what was kept by tick is wrong.
        replica.remote = Default::default();
    }
    // T08-169, T08-170: the repeated record of who is missing here, or of whom something was not heard, counts as a new one.
    let lacks = |slot| session.gameplay.replica_lacks(slot, &replica.astray);
    let Some(decoded) = decode_snapshot(bytes, &lacks) else {
        replica.refused += 1;
        tracing::warn!(
            len = bytes.len(),
            "T08-036: a snapshot could not be read; ignored"
        );
        return;
    };
    let first = replica.applied == 0;
    let back = replica.back;
    let mut new_world = first;
    if first {
        // A client that joins late takes the host's epoch as it is: nothing to rebuild.
        replica.epoch = decoded.epoch;
    }
    // T08-057: the epoch counts the host's world rebuilds. An older one is from before a wipe and
    // is dropped; a newer one needs a whole snapshot, and the world made again, first.
    // T08-083: an overtaken snapshot has an older tick (dropped above), so newer ones that keep disagreeing mean that
    // the replica's epoch is the wrong one.
    let order = (decoded.epoch.wrapping_sub(replica.epoch) as i8).cmp(&0);
    let insisted = order != std::cmp::Ordering::Equal && tick > replica.last_tick && {
        let (epoch, run) = replica.stray_epoch;
        let run = if epoch == decoded.epoch { run } else { 0 };
        replica.stray_epoch = (decoded.epoch, run.saturating_add(1));
        run.saturating_add(1) >= STRAY_EPOCH_LIMIT
    };
    match order {
        std::cmp::Ordering::Less => {
            if !insisted {
                return;
            }
            replica.epoch = decoded.epoch;
        }
        std::cmp::Ordering::Greater => {
            if decoded.world.partial && !insisted {
                return;
            }
            replica.epoch = decoded.epoch;
            new_world = true;
            session.replica_rebuild();
        }
        // T12-027: one whose connection came back still has the world of the epoch he knew.
        std::cmp::Ordering::Equal => {
            if first && back.is_some_and(|b| b.epoch != decoded.epoch) {
                session.replica_rebuild();
            }
        }
    }
    let Some(replica) = session.replica.as_mut() else {
        return;
    };
    replica.stray_epoch = Default::default();
    replica.last_tick = tick;
    replica.acked_input_tick = acked_input_tick;
    if acked_input_tick != 0 {
        replica.remote.lead_ticks = tick.saturating_sub(acked_input_tick);
        replica.remote.clock_gap = Some(i64::from(tick) - i64::from(acked_input_tick));
    }
    replica.applied += 1;
    let local = replica.local;
    replica.players.clone_from(&decoded.players);
    let (kills, play_time, score) = (decoded.kills, decoded.play_time, decoded.score);
    let missed = session.gameplay_mut().replica_apply(&decoded.world);
    if let Some(replica) = session.replica.as_mut() {
        if new_world {
            replica.astray = Default::default();
        }
        let gone = (session.gameplay).replica_compare(&decoded.listed, &mut replica.astray);
        session.gameplay.replica_take_away(&gone);
    }
    session.gameplay.replica_keep_mechanisms(tick);
    if missed > 0 {
        tracing::debug!(
            missed,
            "T08-036: snapshot entities that could not be placed"
        );
    }
    if !session.projectiles.apply_replicated_for(
        &decoded.projectiles,
        Some(local.0),
        acked_input_tick,
    ) {
        tracing::warn!("T08-036: the projectiles of a snapshot could not be read");
    }
    // T08-071: what the walker collides with is the host's now. A broken static model leaves the
    // static world, the movers stand where their clips have them, and the moving colliders (doors,
    // movers, props) are made again.
    session.settle_scenery();
    session.gameplay.place_movers();
    session.gameplay.place_colliders(&mut session.physics);
    session.kills = kills;
    session.play_time = play_time;
    session
        .gameplay_mut()
        .replica_set_secrets_found(decoded.secrets);
    // A hostile host may send any number: keep the arithmetic far from overflow.
    let delta = score.saturating_sub(session.game_mode.score());
    if delta != 0 {
        session.game_mode.add_score(delta);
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
    session.remote_push(
        tick,
        &decoded.players,
        &puppets,
        &decoded.world,
        &decoded.still,
    );
    let listed: Vec<PlayerSlot> = decoded.players.iter().map(|p| p.slot).collect();
    session.keep_only_seats(&listed);
    decoded.rules.follow(session);
    for p in &decoded.players {
        // A slot past the seats the game has is a lie (or a newer host): not seated, not touched.
        if p.slot.index() >= crate::coop::MAX_PLAYERS {
            continue;
        }
        if session.player_name(p.slot).is_none() {
            let told = session
                .replica
                .as_mut()
                .and_then(|r| r.names.remove(&p.slot.0));
            let name = told.unwrap_or_else(|| format!("Player {}", u16::from(p.slot.0) + 1));
            session.seat_player(p.slot, &name);
        }
        session.set_held_weapon(p.slot, p.weapon);
        session.set_held_left_weapon(p.slot, p.left_weapon);
        session.as_player(p.slot, |s| {
            // T08-045: the power-up timers are the host seat's.
            let now = s.play_time;
            s.power_ups.set_centis_left(now, &p.inventory.power_ups);
            s.vitals.set_replicated(p.health, p.armor, p.alive);
            s.fell = i32::from(p.fell);
            // T08-055: the record the scripts and the hunt read follows at once, not at the
            // seat's next step.
            s.sync_player_record();
            // T09-775: and its lives.
            s.game_mode.set_lives_state(p.lives, p.out_of_lives);
            // T08-055: the seat's stats are the host's (the scoreboard reads them).
            s.deaths = p.deaths;
            if let Some(Some(seat)) = s.seat_info.get_mut(p.slot.index()) {
                seat.kills = p.kills;
                seat.score = p.score;
            }
            // T08-091: who sits in a ride, before anything is said about where he stands.
            s.follow_ride(p);
            // A client carries nothing itself: this is all `hands_busy` reads there.
            s.fire_taken = p.hands_busy;
            // The local player is predicted: reconciled with what the host did with the input
            // it acknowledges (T08-042). The others are placed from the interpolators below.
            if !slot_is_remote(p.slot, local) {
                super::coop_predict::reconcile(s, acked_input_tick, p);
            }
        });
    }
    // T08-015: the lifts and doors are drawn with the local player, at his newest predicted tick.
    session.mechanisms_to_newest();
    session.place_remote();
    // T08-098: who comes in stands at the current chapter's place, which may be a later one than his level began with, and
    // looks as it does. (The heading in the snapshot is that of an input he has not sent yet.)
    // T12-027: not one whose connection came back: he stands where he stood, unless his seat was given up meanwhile.
    if first
        && let Some(place) = session.gameplay.current_chapter_placement()
        && back.is_none_or(|b| {
            let feet = replica_feet(session, local);
            feet.distance(place.position) < AT_THE_CHAPTER
                && feet.distance(b.feet) > super::coop_predict::TELEPORT_DISTANCE
        })
    {
        session.camera.set_view(place.yaw, 0.0);
    }
    if new_world {
        show_host_camera(session);
    }
}

/// T08-081: the camera the host said plays, on a world made after the message (the first snapshot, a rebuild).
fn show_host_camera(session: &mut PlaySession) {
    let Some((camera, clip)) = session.replica.as_ref().and_then(|r| r.camera.clone()) else {
        return;
    };
    let id = session.gameplay.replica_local_id(camera);
    if !session.gameplay.replica_camera_start(id, &clip) {
        tracing::debug!("T08-075: the host's camera cannot be shown here; ignored");
    }
}

fn slot_is_remote(slot: PlayerSlot, local: PlayerSlot) -> bool {
    slot != local
}

/// Applies one event ([`take_events`]); bytes that are not an event are ignored, and so is an
/// event that arrives before the first snapshot (what happened before this client joined is not
/// replayed).
pub fn apply_event(session: &mut PlaySession, bytes: &[u8]) {
    let Some(event) = NetEvent::decode(bytes) else {
        tracing::warn!(
            len = bytes.len(),
            "T08-037: an event could not be read; ignored"
        );
        return;
    };
    // T09-009: the looks do not depend on the world.
    if let NetEvent::Looks(looks) = &event {
        if session.replica.is_some() {
            session.player_looks = looks
                .iter()
                .filter(|(slot, _)| slot.index() < crate::coop::MAX_PLAYERS)
                .map(|(slot, look)| (slot.0, crate::player_look::clean_id(look)))
                .collect();
        }
        return;
    }
    // T08-023b: the difficulty of a co-op game is the host's; a client's session (its menus, its auto-aim
    // factor) takes it. Its own setting waits (T09-237) and is not touched.
    if let NetEvent::Difficulty(level) = &event {
        if session.replica.is_some()
            && let Some(difficulty) = crate::difficulty::Difficulty::from_index(*level)
            && crate::rules::GameMode::rules(&session.game_mode).difficulty() != difficulty
        {
            session.set_difficulty(difficulty);
        }
        return;
    }
    // T08-069: names do not depend on the world: taken before the first snapshot too.
    if let NetEvent::Roster(names) = &event {
        let Some(replica) = session.replica.as_mut() else {
            return;
        };
        replica.team = Some(names.iter().map(|(s, n)| (s.0, n.clone())).collect());
        for (slot, name) in names.iter().cloned() {
            if slot.index() >= crate::coop::MAX_PLAYERS {
                continue;
            }
            if session.player_name(slot).is_some() {
                session.set_player_name(slot, &name);
            } else if let Some(r) = session.replica.as_mut() {
                r.names.insert(slot.0, name);
            }
        }
        return;
    }
    let Some(replica) = session.replica.as_mut() else {
        return;
    };
    // T08-081: what the host's camera does is remembered, so that a world made later shows it too.
    match &event {
        NetEvent::CameraStarted { camera, clip } => replica.camera = Some((*camera, clip.clone())),
        NetEvent::CameraEnded => replica.camera = None,
        _ => {}
    }
    if replica.applied == 0 {
        // T08-113: what is told once, and holds whatever the world looks like, is not dropped: the end of the level and
        // of the campaign (the host's world stands then, so no snapshot follows them), and for a player whose connection
        // came back also what was said and where he was turned meanwhile.
        let (local, back) = (replica.local, replica.back.is_some());
        match event {
            NetEvent::CampaignEnd(_) | NetEvent::LevelExit(_) => keep_for_app(session, event),
            NetEvent::Chat { .. } if back => keep_for_app(session, event),
            NetEvent::View { slot, yaw, pitch } if back && slot == local => {
                session.camera.set_view(yaw, pitch);
            }
            _ => replica.events_before_join = replica.events_before_join.saturating_add(1),
        }
        return;
    }
    // T08-154: the end of the level is known at once, so that this player reads its statistics too.
    if let NetEvent::LevelExit(path) = &event {
        session.gameplay.replica_level_exit(path);
    }
    // T08-093: the own shots and breath are shown here as they happen.
    let local = replica.local;
    if event.shown_by() == Some(local) {
        return;
    }
    for name in event.file_names() {
        if replica.named.contains(name) {
            continue;
        }
        if replica.named.len() >= MAX_NAMED_FILES {
            return;
        }
        replica.named.insert(name.to_owned());
        if replica.named.len() == MAX_NAMED_FILES {
            tracing::warn!(
                "T08-161: the host names too many files; events with new ones are left out"
            );
        }
    }
    let sound = event.to_world_sound(&|host| session.gameplay.replica_local_id(host));
    if let Some(sound) = sound {
        session.gameplay.inject_world_sound(sound);
        return;
    }
    let gameplay = &session.gameplay;
    if let Some(mut fx) = event.to_fx(&|host| gameplay.replica_local_id(host)) {
        // T09-829: what the app asks the worlds for, as on the host.
        match (&mut fx, &event) {
            (crate::combat_fx::CombatFx::Burst(b), NetEvent::Burst { velocity, .. }) => {
                b.id = session.projectiles.note_replica_burst(*velocity);
            }
            (
                crate::combat_fx::CombatFx::Death(d),
                NetEvent::Death {
                    entity, velocity, ..
                },
            ) => {
                session.gameplay.note_death_velocity(d.entity, *velocity);
                if let Some(own) = session.gameplay.replica_own_model(*entity) {
                    d.params_path = own;
                }
            }
            _ => {}
        }
        // T08-070: the host's burst ends the missile this client predicted of it, at once.
        if let crate::combat_fx::CombatFx::Burst(b) = &fx {
            session.projectiles.end_predicted_at(b.source, b.position);
        }
        session.fx.push(fx);
        return;
    }
    match event {
        // T08-075: the host's camera sequence plays here from this world's own camera data; the app reads the
        // world's current camera as it does on the host. A camera or clip this world lacks shows nothing.
        NetEvent::CameraStarted { .. } => show_host_camera(session),
        NetEvent::CameraEnded => session.gameplay.replica_camera_stop(),
        // T08-076: the music the host's scripts and fights chose.
        NetEvent::Music(sync) => session.gameplay.apply_music_sync(&sync),
        // T06-015b: the level's sound entities, which only the host's scripts command.
        NetEvent::StaticSound(command) => {
            session
                .gameplay
                .inject_static_sound(local_command(&session.gameplay, command));
        }
        NetEvent::StaticLoops(ids) => follow_loops(&mut session.gameplay, &ids),
        // T08-077: the clips the host's scripts started.
        NetEvent::ScriptClips(told) => {
            for entity in &told {
                session.gameplay.replica_set_clips(entity);
            }
        }
        NetEvent::PuppetSound {
            entity,
            params_path,
            scheme,
            at,
        } => {
            let params_path = session.gameplay.replica_own_model(entity).or(params_path);
            let entity = session.gameplay.replica_local_id(entity);
            session
                .gameplay
                .inject_voice(crate::action_run::SoundRequest {
                    entity,
                    position: at,
                    scheme_id: scheme,
                    params_path,
                });
        }
        NetEvent::Effect {
            effect,
            at,
            rotation,
            stretch,
            ..
        } => {
            let event = crate::entities::EffectEvent {
                effect,
                position: at,
                rotation,
                stretch,
            };
            session.gameplay.queue_effect(event, None);
        }
        // T08-096: a respawn, a teleport or a ride turned him.
        NetEvent::View { slot, yaw, pitch } => {
            if slot == local {
                session.camera.set_view(yaw, pitch);
            }
        }
        NetEvent::Say(line) => session.gameplay.inject_message(line),
        NetEvent::Mission(sync) => session.gameplay.apply_mission_sync(&sync),
        // T08-063: what the host seat took is heard by its taker, and near ones, quieter, by the others.
        NetEvent::PickedUp { slot, model } => {
            let sound = if slot == local_slot(session) {
                crate::world_sounds::WorldSound::PickedUp { model }
            } else {
                crate::world_sounds::WorldSound::OtherPickup {
                    model,
                    position: replica_feet(session, slot),
                }
            };
            session.gameplay.inject_world_sound(sound);
        }
        // T08-063: pain and death cries, from the host's edges (the host seat makes the same ones itself).
        NetEvent::PlayerHurt { slot, amount, from } => {
            let now = session.play_time;
            let mine = slot == local_slot(session);
            if mine {
                session.note_hurt_for_prediction();
            }
            let feet = replica_feet(session, slot);
            if let Some(replica) = session.replica.as_mut() {
                let last = replica.wound_at.get(&slot.0).copied();
                if last.is_none_or(|l| now - l >= crate::world_sounds::WOUND_GAP || now < l) {
                    replica.wound_at.insert(slot.0, now);
                    // T09-951: under water it is the other cry, as on the host.
                    let event = if mine && session.breath.is_under() {
                        "WoundWater"
                    } else {
                        crate::world_sounds::wound_event(f32::from(amount))
                    };
                    session
                        .gameplay
                        .inject_world_sound(voice_of(mine, slot, event, feet));
                }
            }
            keep_for_app(session, NetEvent::PlayerHurt { slot, amount, from });
        }
        NetEvent::PlayerDied { slot, cause } => {
            if let Some(Some(seat)) = session.seat_info.get_mut(slot.index()) {
                seat.death = cause;
            }
            let mine = slot == local_slot(session);
            let feet = replica_feet(session, slot);
            let event = if mine && session.breath.is_under() {
                "DeathWater"
            } else {
                "Death"
            };
            session
                .gameplay
                .inject_world_sound(voice_of(mine, slot, event, feet));
            keep_for_app(session, NetEvent::PlayerDied { slot, cause });
        }
        other => {
            if let Some(replica) = session.replica.as_mut()
                && replica.events.len() < MAX_REPLICA_EVENTS
            {
                replica.events.push(other);
            }
        }
    }
}

/// The host's `command` with this world's entity (the same id for what the level placed).
fn local_command(gameplay: &GameplayWorld, command: StaticSoundCommand) -> StaticSoundCommand {
    use StaticSoundCommand as C;
    let local = |id: EntityId| gameplay.replica_local_id(id.to_u64());
    match command {
        C::PlayOnce(id) => C::PlayOnce(local(id)),
        C::PlayOnceWait(id, fade_in, fade_out) => C::PlayOnceWait(local(id), fade_in, fade_out),
        C::PlayLooping(id) => C::PlayLooping(local(id)),
        C::Stop(id) => C::Stop(local(id)),
        C::StopLooping(id) => C::StopLooping(local(id)),
    }
}

/// Makes the looping sound entities here those of the host's list.
fn follow_loops(gameplay: &mut GameplayWorld, ids: &[u64]) {
    let wanted: Vec<EntityId> = ids.iter().map(|&h| gameplay.replica_local_id(h)).collect();
    // A full list may have been cut: nothing is stopped on its word.
    if wanted.len() < events::MAX_STATIC_LOOPS {
        for id in gameplay.looping_static_sounds() {
            if !wanted.contains(&id) {
                gameplay.inject_static_sound(StaticSoundCommand::Stop(id));
            }
        }
    }
    for id in wanted {
        gameplay.inject_static_sound(StaticSoundCommand::PlayLooping(id));
    }
}

/// Keeps `event` for the app ([`PlaySession::take_replica_events`]), within the cap.
fn keep_for_app(session: &mut PlaySession, event: NetEvent) {
    if let Some(replica) = session.replica.as_mut()
        && replica.events.len() < MAX_REPLICA_EVENTS
    {
        replica.events.push(event);
    }
}

/// The seat of this screen on a replica.
fn local_slot(session: &PlaySession) -> PlayerSlot {
    session.replica.as_ref().map_or(PlayerSlot(0), |r| r.local)
}

/// Where the replica last saw the feet of `slot` (the origin when it is not known).
fn replica_feet(session: &PlaySession, slot: PlayerSlot) -> Vec3 {
    session
        .replica
        .as_ref()
        .and_then(|r| r.players.iter().find(|p| p.slot == slot))
        .map_or(Vec3::ZERO, |p| p.feet)
}

/// A cry of the player in `slot`: the listener's own when `mine`, else placed at the head over `feet`.
fn voice_of(
    mine: bool,
    slot: PlayerSlot,
    event: &'static str,
    feet: Vec3,
) -> crate::world_sounds::WorldSound {
    if mine {
        crate::world_sounds::WorldSound::Player { event }
    } else {
        crate::world_sounds::WorldSound::OtherPlayer {
            slot,
            event,
            position: feet + Vec3::Y * 1.6,
        }
    }
}

struct Decoded {
    epoch: u8,
    players: Vec<PlayerNet>,
    kills: u32,
    score: i64,
    play_time: f32,
    secrets: u32,
    world: WorldNet,
    /// The puppets, items and props the host has, also those this snapshot says nothing new of (T08-169).
    listed: Vec<crate::entities::replica_list::Slot>,
    /// Those of them that it says nothing new of, where the host last said they are (T08-170).
    still: Vec<super::coop_predict::PuppetRef>,
    projectiles: Vec<u8>,
    rules: HostRules,
}

fn place_of(b: &BodyNet) -> super::coop_predict::PuppetRef {
    super::coop_predict::PuppetRef {
        id: b.id,
        position: b.position,
        transform: b.transform,
    }
}

/// Reads a snapshot. A repeated record that this world `lacks` counts as a new one.
fn decode_snapshot(
    bytes: &[u8],
    lacks: &dyn Fn(crate::entities::replica_list::Slot) -> bool,
) -> Option<Decoded> {
    let mut r = Reader::new(bytes);
    if r.u8()? != VERSION {
        return None;
    }
    let epoch = r.u8()?;
    let _viewer = r.u8()?;
    let partial = r.u8()? != 0;
    let count = usize::from(r.u8()?);
    let players = (0..count).map(|_| r.player()).collect::<Option<Vec<_>>>()?;
    let kills = r.u32()?;
    let score = r.i64()?.clamp(-MAX_SCORE, MAX_SCORE);
    let play_time = r.u32()? as f32 / 1000.0;
    let secrets = r.u32()?;
    let mut world = WorldNet {
        partial,
        ..WorldNet::default()
    };
    world.progress.chapter = EntityId::from_u64(r.u64()?);
    let has_counter = r.u8()? != 0;
    let counter = (r.i32()?, r.i32()?);
    world.progress.counter = has_counter.then_some(counter);
    let has_timer = r.u8()? != 0;
    let timer = (r.u32()? as f32 / 1000.0, r.u32()? as f32 / 1000.0);
    world.progress.timer = has_timer.then_some(timer);
    let mut listed = Vec::new();
    let mut still = Vec::new();
    let mut flags: [Vec<bool>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for (section, flag) in flags.iter_mut().enumerate() {
        let n = usize::from(r.u16()?);
        let map = r.take(n.div_ceil(8))?;
        let mut present: Vec<bool> = (0..n).map(|i| map[i / 8] >> (i % 8) & 1 != 0).collect();
        for on in &mut present {
            // Of a repeated record only the place is kept, unless it is news here.
            let from = r.at;
            let hash =
                |r: &Reader<'_>| crate::entities::replica_list::hash_of(&r.bytes[from..r.at]);
            match section {
                0 => {
                    let p = r.puppet()?;
                    let slot = (p.id, hash(&r));
                    listed.push(slot);
                    *on = *on || lacks(slot);
                    if *on {
                        world.puppets.push(p);
                    } else {
                        still.push(super::coop_predict::PuppetRef {
                            id: p.id,
                            position: p.position,
                            transform: p.transform,
                        });
                    }
                }
                1 => {
                    let b = r.body()?;
                    let slot = (b.id, hash(&r));
                    listed.push(slot);
                    *on = *on || lacks(slot);
                    if *on {
                        world.items.push(b);
                    } else {
                        still.push(place_of(&b));
                    }
                }
                _ => {
                    let b = r.body()?;
                    let slot = (b.id, hash(&r));
                    listed.push(slot);
                    *on = *on || lacks(slot);
                    if *on {
                        world.props.push(b);
                    } else {
                        still.push(place_of(&b));
                    }
                }
            }
        }
        *flag = present;
    }
    let n = usize::from(r.u16()?);
    for _ in 0..n {
        world
            .breakables
            .push((EntityId::from_u64(r.u64()?), r.u16()?));
    }
    let mut next = 0;
    for &on in &flags[0] {
        let blob = r.blob()?;
        if on {
            let (intent, locomotion, tools, gun): (AnimIntent, _, _, i16) =
                read_blob(blob).or_else(|| read_blob(blob).map(|(i, l)| (i, l, Vec::new(), 0)))?;
            let p = world.puppets.get_mut(next)?;
            p.tools = tools;
            p.gun = gun;
            p.intent = intent;
            p.locomotion = locomotion;
            next += 1;
        }
    }
    world.doors = read_blob::<Vec<(EntityId, DoorRuntime)>>(r.blob()?)?;
    world.movers = read_blob::<Vec<(EntityId, MoverRuntime)>>(r.blob()?)?;
    world.portals = read_blob::<Vec<(EntityId, bool, f32)>>(r.blob()?)?;
    world.hands = read_blob::<crate::entities::HandLooks>(r.blob()?)?;
    world.effects = r.blob()?.to_vec();
    world.switches = read_blob::<crate::entities::SwitchesNet>(r.blob()?)?;
    world.body_tools = read_blob::<Vec<(EntityId, Vec<u32>)>>(r.blob()?)?;
    let projectiles = r.blob()?.to_vec();
    world.corpses = read_blob::<Vec<crate::entities::Corpse>>(r.blob()?)?;
    world.corpses.retain(crate::entities::Corpse::is_drawable);
    let exit = r.string().filter(|name| name.len() <= MAX_SNAPSHOT_NAME)?;
    world.progress.level_exit = (!exit.is_empty()).then_some(exit);
    let n = usize::from(r.u16()?);
    for _ in 0..n {
        world.destroyed.push(EntityId::from_u64(r.u64()?));
    }
    let mut rules = HostRules::default();
    // T08-151: a host up to 0.1.5 ends here.
    while r.at < bytes.len() {
        let kind = r.u8()?;
        let blob = r.blob()?;
        if kind == ADDED_DEEDS {
            world.deeds = Some(read_deeds(blob)?);
        } else if kind == ADDED_FULL_HEALTH {
            world.full_health = read_full_health(blob)?;
        } else if kind == ADDED_RULES {
            rules = HostRules::read(blob)?;
        }
    }
    Some(Decoded {
        epoch,
        players,
        kills,
        score,
        play_time,
        secrets,
        world,
        listed,
        still,
        projectiles,
        rules,
    })
}

/// A MessagePack blob of a snapshot or an event, `None` when it is broken or holds a number that is not one.
fn read_blob<T: serde::de::DeserializeOwned>(blob: &[u8]) -> Option<T> {
    if !free_of_nan(blob) {
        return None;
    }
    rmp_serde::from_slice(blob).ok()
}

/// Whether the MessagePack value `bytes` starts with is whole and holds no NaN (which would spread into positions
/// and angles). Walks without recursion; infinities pass, the game itself uses them.
pub(crate) fn free_of_nan(bytes: &[u8]) -> bool {
    fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
        let (head, tail) = b.split_at_checked(n)?;
        *b = tail;
        Some(head)
    }
    fn length(b: &mut &[u8], n: usize) -> Option<usize> {
        Some(
            take(b, n)?
                .iter()
                .fold(0, |v, &x| (v << 8) | usize::from(x)),
        )
    }
    fn walk(mut b: &[u8]) -> Option<()> {
        // Values still to read: a container adds its members, each takes at least a byte.
        let mut left: u64 = 1;
        while left > 0 {
            left -= 1;
            let tag = take(&mut b, 1)?[0];
            let (skip, more) = match tag {
                0x00..=0x7f | 0xc0 | 0xc2 | 0xc3 | 0xe0..=0xff => (0, 0),
                0x80..=0x8f => (0, u64::from(tag & 0x0f) * 2),
                0x90..=0x9f => (0, u64::from(tag & 0x0f)),
                0xa0..=0xbf => (usize::from(tag & 0x1f), 0),
                0xc4 | 0xd9 => (length(&mut b, 1)?, 0),
                0xc5 | 0xda => (length(&mut b, 2)?, 0),
                0xc6 | 0xdb => (length(&mut b, 4)?, 0),
                0xc7 => (length(&mut b, 1)?.checked_add(1)?, 0),
                0xc8 => (length(&mut b, 2)?.checked_add(1)?, 0),
                0xc9 => (length(&mut b, 4)?.checked_add(1)?, 0),
                0xca => {
                    let v = f32::from_be_bytes(take(&mut b, 4)?.try_into().ok()?);
                    if v.is_nan() {
                        return None;
                    }
                    (0, 0)
                }
                0xcb => {
                    let v = f64::from_be_bytes(take(&mut b, 8)?.try_into().ok()?);
                    if v.is_nan() {
                        return None;
                    }
                    (0, 0)
                }
                0xcc | 0xd0 => (1, 0),
                0xcd | 0xd1 => (2, 0),
                0xce | 0xd2 => (4, 0),
                0xcf | 0xd3 => (8, 0),
                0xd4..=0xd8 => ((1_usize << (tag - 0xd4)) + 1, 0),
                0xdc => (0, length(&mut b, 2)? as u64),
                0xdd => (0, length(&mut b, 4)? as u64),
                0xde => (0, length(&mut b, 2)? as u64 * 2),
                0xdf => (0, length(&mut b, 4)? as u64 * 2),
                0xc1 => return None,
            };
            take(&mut b, skip)?;
            left = left.checked_add(more)?;
        }
        Some(())
    }
    walk(bytes).is_some()
}

impl PlaySession {
    /// T08-077: the flames are the session's: written into the host's puppet records.
    fn mark_burning(&self, net: &mut WorldNet) {
        if self.flames.is_empty() {
            return;
        }
        for (id, flames) in self.flames.burning() {
            if let Some(entity) = self.gameplay.puppet_of_target(id)
                && let Ok(at) = net.puppets.binary_search_by_key(&entity, |p| p.id)
            {
                net.puppets[at].burning = u8::try_from(flames).unwrap_or(6).min(6) + 1;
            }
        }
    }

    /// This session's own player as the snapshot sends them.
    fn player_net(&self, slot: PlayerSlot) -> Option<PlayerNet> {
        let i = self.player_info(slot)?;
        let stats = self.player_stats(slot).unwrap_or_default();
        let ride = self.ride_net(slot);
        Some(PlayerNet {
            slot,
            alive: i.alive,
            weapon: i.held_weapon,
            feet: i.feet,
            yaw: i.yaw,
            pitch: i.pitch,
            health: i.health,
            armor: i.armor,
            velocity: ride.map_or(i.velocity, |(_, v)| v),
            grounded: i.grounded,
            crouched: i.crouched,
            inventory: i.inventory,
            kills: stats.kills,
            score: stats.score,
            deaths: stats.deaths,
            left_weapon: i.held_left_weapon,
            lives: self.seat_lives(slot).0,
            out_of_lives: self.seat_lives(slot).1,
            hands_busy: self.seat_hands_busy(slot),
            fell: self.seat_fell(slot),
            ride: ride.map(|(r, _)| r),
        })
    }

    /// The next snapshot for `slot` is a whole one (a client came or went).
    pub fn coop_resync(&self, slot: PlayerSlot) {
        self.coop_views
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .resync(slot.0);
    }

    /// Every client's next snapshot is a whole one (T08-057: the world was made again).
    pub(super) fn coop_views_resync_all(&self) {
        self.coop_views
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .resync_all();
    }

    /// Tells the relevancy filter which snapshots the client in `slot` confirmed, and the host tick
    /// the next one is sent under (T08-056).
    pub fn coop_set_client_ack(&self, slot: u8, send_tick: u32, acked_ticks: &[u32]) {
        self.coop_views
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .set_client_ack(slot, send_tick, acked_ticks);
    }

    /// Sets the relevancy and byte-budget knobs for every client (T08-051).
    pub fn set_coop_budget(&self, budget: relevancy::Budget) {
        self.coop_views
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .config = budget;
    }

    /// T08-018b: the bytes of each part of the snapshots sent to `slot`, averaged, before delta coding; `None` before
    /// the first snapshot (or on a replica).
    #[must_use]
    pub fn coop_snapshot_parts(&self, slot: PlayerSlot) -> Option<parts::PartsAverage> {
        self.coop_views
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .parts(slot.0)
    }

    /// For tools (T08-116): in which snapshot `slot`'s client was last sent `id`, whether it confirmed it, and the number
    /// of the latest snapshot made for it.
    #[must_use]
    pub fn coop_sent_in(&self, slot: PlayerSlot, id: EntityId) -> Option<(Option<u32>, bool, u32)> {
        self.coop_views
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .sent_in(slot.0, id)
    }

    /// For tools (T08-118): the snapshots made for `slot` from now on say what became of `id`.
    pub fn coop_watch(&self, slot: PlayerSlot, id: Option<EntityId>) {
        self.coop_views
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .watch(slot.0, id);
    }

    /// For tools (T08-118): how the host keeps the confirmations of `slot`, in a line.
    #[must_use]
    pub fn coop_ack_state(&self, slot: PlayerSlot) -> String {
        self.coop_views
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .ack_state(slot.0)
    }

    /// For tools (T08-118): what the filter made of the watched entity in the last snapshot made for `slot`.
    #[must_use]
    pub fn coop_verdict(&self, slot: PlayerSlot) -> Option<relevancy::Verdict> {
        self.coop_views
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .verdict(slot.0)
    }

    /// What the last snapshot for `slot` cost and left out (T08-051).
    #[must_use]
    pub fn coop_budget_stats(&self, slot: PlayerSlot) -> Option<relevancy::BudgetStats> {
        self.coop_views
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .stats(slot.0)
    }

    /// T08-057: a replica makes its world again from its own copy of the level, as the host did
    /// when it went back to the chapter, so what the level placed has the same ids again.
    pub(super) fn replica_rebuild(&mut self) {
        let Some(level) = self.level_boot.as_deref() else {
            tracing::warn!("T08-057: a replica has no copy of the level to rebuild from");
            return;
        };
        // T08-083: a script's one-shot sound that arrived with the rebuild and was not heard yet survives it (the loops
        // are told again by the host).
        let unheard = self.gameplay.take_static_sound_commands();
        self.gameplay.replica_reset(level);
        for command in unheard {
            use crate::entities::StaticSoundCommand as C;
            if matches!(command, C::PlayOnce(_) | C::PlayOnceWait(..)) {
                self.gameplay.inject_static_sound(command);
            }
        }
        self.gameplay.replica_start_anims();
        let solidity = self.gameplay.static_solidity();
        self.physics.set_static_solid(&solidity);
        self.projectiles = Default::default();
        self.fx = Default::default();
        self.flames = Flames::new();
        self.impact_marks = Default::default();
        self.last_explosions.clear();
        self.last_kills.clear();
        self.weapon_contacts.clear();
        self.player_hits.clear();
        self.restored = true;
        if let Some(r) = self.replica.as_mut() {
            r.remote = Default::default();
        }
    }

    /// How many times this host made its world again after a team wipe (T08-057).
    #[must_use]
    pub fn world_epoch(&self) -> u8 {
        self.world_epoch
    }

    /// Whether a sprint counts in the water here (T09-896): everywhere but on a guest whose host has not said that it knows of
    /// it.
    #[must_use]
    pub fn sprints_in_water(&self) -> bool {
        self.replica.as_ref().is_none_or(|r| r.water_sprint)
    }

    /// Whether the players of this server may vote for another level (T10-151): on a guest, what the host says.
    #[must_use]
    pub fn level_votes(&self) -> bool {
        self.replica
            .as_ref()
            .map_or(self.level_votes, |r| r.level_votes)
    }

    /// Says to the guests whether they may ([`Self::level_votes`]).
    pub fn set_level_votes(&mut self, on: bool) {
        self.level_votes = on;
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

    /// The host's events that have no queue of their own, since the last call, in order: a
    /// [`NetEvent::Message`], [`NetEvent::Sound`] (play the file in 3D at the place),
    /// [`NetEvent::PickedUp`] (the HUD line and the model's `Pickup` sound when the slot is the
    /// local one, the sound only otherwise), [`NetEvent::PlayerDied`], [`NetEvent::PlayerRespawned`],
    /// [`NetEvent::PlayerHurt`] (the damage edges when the slot is the local one),
    /// [`NetEvent::WeaponFired`] (the sound and the flash of a player that is not the local one),
    /// [`NetEvent::PuppetDied`], [`NetEvent::PuppetHit`], [`NetEvent::Checkpoint`] and
    /// [`NetEvent::LevelExit`]. The sounds, voices, effects and script lines of the host are not
    /// here: they are in the queues the app drains for a normal session.
    pub fn take_replica_events(&mut self) -> Vec<ReplicaEvent> {
        self.replica
            .as_mut()
            .map(|r| std::mem::take(&mut r.events))
            .unwrap_or_default()
    }

    /// How many events arrived before the first snapshot and were dropped.
    #[must_use]
    pub fn replica_events_before_join(&self) -> u32 {
        self.replica.as_ref().map_or(0, |r| r.events_before_join)
    }

    /// How many events a host dropped for the per-tick cap.
    #[must_use]
    pub fn coop_events_dropped(&self) -> usize {
        self.coop_host.dropped
    }

    /// Whether this host is copying its sounds and effects for clients (more than one seat).
    #[must_use]
    pub fn coop_events_on(&self) -> bool {
        self.coop_host.on
    }

    /// The player in `slot` marks what he looks at (T09-012): every screen of the team shows the place. Nothing
    /// happens for a dead player, for one who looks at the sky, or too soon after his last mark.
    pub(super) fn ping(&mut self, slot: PlayerSlot) {
        let last = self.coop_host.pinged_at.get(&slot.0);
        if !self.coop_host.on || last.is_some_and(|&t| self.net_tick.wrapping_sub(t) < PING_GAP) {
            return;
        }
        let seen = self.as_player(slot, |s| {
            let camera = s.camera();
            let far = s.vitals.is_alive().then(|| s.view_ray_distance(&camera));
            let distance = far.flatten()?;
            let enemy = s.aimed_puppet(&camera).filter(|a| a.marked);
            let ahead = camera.position + camera.rotation * Vec3::NEG_Z * distance;
            Some((enemy.map_or(ahead, |a| a.centre), enemy.is_some()))
        });
        let Some((at, enemy)) = seen.flatten() else {
            return;
        };
        self.coop_host.pinged_at.insert(slot.0, self.net_tick);
        if self.coop_host.pings.len() < MAX_PINGS {
            self.coop_host.pings.push(Ping { slot, at, enemy });
        }
        self.coop_note(NetEvent::Ping { slot, at, enemy });
    }

    /// The player in `slot` says `text` to everybody (T10-014b): control characters are left out and it is cut to
    /// [`MAX_CHAT_CHARS`]; nothing happens for one with no words.
    pub fn chat(&mut self, slot: PlayerSlot, text: &str) {
        // T09-009: not words but who the player wants to look like; no key types this mark.
        if let Some(look) = text.strip_prefix(crate::player_look::LOOK_MARK) {
            self.set_player_look(slot, look);
            return;
        }
        let clean: String = text
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_CHAT_CHARS)
            .collect();
        if clean.is_empty() {
            return;
        }
        if self.coop_host.chat.len() < MAX_CHAT_KEPT {
            self.coop_host.chat.push((slot, clean.clone()));
        }
        self.coop_note(NetEvent::Chat { slot, text: clean });
    }

    /// What was said since the last call, on a host (a client gets [`NetEvent::Chat`]).
    pub fn take_chat(&mut self) -> Vec<(PlayerSlot, String)> {
        std::mem::take(&mut self.coop_host.chat)
    }

    /// Who plays, by seat (T10-041): the seats of a host; on a client what the host last told, `None` before it did.
    #[must_use]
    pub fn team(&self) -> Option<BTreeMap<u8, String>> {
        if let Some(replica) = &self.replica {
            return replica.team.clone();
        }
        let named = |s: PlayerSlot| Some((s.0, self.player_name(s)?.to_owned()));
        Some(self.seated().into_iter().filter_map(named).collect())
    }

    /// The places marked since the last call, on a host (a client gets [`NetEvent::Ping`]).
    pub fn take_pings(&mut self) -> Vec<Ping> {
        std::mem::take(&mut self.coop_host.pings)
    }

    /// Records `event` for the clients when this is a host with remote players seated.
    /// Sends the roster of names with the next [`take_events`] (T08-069).
    pub(super) fn coop_roster_now(&mut self) {
        self.coop_host.roster_in = 0;
    }

    pub(super) fn coop_note(&mut self, event: NetEvent) {
        if self.coop_host.on && self.coop_host.pending.len() < MAX_PENDING_EVENTS {
            self.coop_host.pending.push(event);
        }
    }

    /// The host turned the view of the seat at play (a respawn, a teleport, a ride): its client is to look that way.
    pub(super) fn coop_note_turned(&mut self) {
        if self.replica.is_none() && self.active != self.local {
            self.coop_note(NetEvent::View {
                slot: self.active,
                yaw: self.camera.yaw(),
                pitch: self.camera.pitch(),
            });
        }
    }

    /// What is remembered of the player who sat in `slot`: the next one is another (T08-113). Without it he who took the
    /// seat of a dead player was told to everybody as back on his feet, and hurt if he came with less health.
    pub(super) fn coop_forget_seat(&mut self, slot: PlayerSlot) {
        self.coop_host.players.remove(&slot.0);
        self.coop_host.fire.remove(&slot.0);
        self.coop_host.pinged_at.remove(&slot.0);
    }

    /// Turns the copying on or off as seats come and go; on, it starts from what is now, so
    /// nothing of before is told.
    pub(super) fn coop_tap_refresh(&mut self) {
        let on = self.replica.is_none() && self.has_remote_seats();
        if on == self.coop_host.on {
            return;
        }
        self.coop_host = HostEvents {
            on,
            dropped: self.coop_host.dropped,
            ..HostEvents::default()
        };
        self.gameplay.net_tap(on);
        self.fx.set_tap(on);
        if on {
            self.coop_host.exit_told = self.gameplay.activated_level_exit().is_some();
            self.coop_host.puppets = self
                .gameplay
                .net_puppet_states()
                .map(|(id, h, a)| (id, (h, a)))
                .collect();
            for slot in self.seated() {
                if let Some(i) = self.player_info(slot) {
                    self.coop_host.players.insert(slot.0, (i.alive, i.health));
                }
            }
        }
    }

    /// Notes a weapon firing: at once when the key goes down, then every [`FIRE_REPEAT`].
    pub(super) fn coop_note_fire(&mut self, slot: PlayerSlot, input: &NetInput, dt: f32) {
        if !self.coop_host.on {
            return;
        }
        let weapon = self.trigger_on(slot, input);
        // T08-175: the others are told by the shot.
        let Some(weapon) = weapon.filter(|w| !self.coop_host.shots_told || is_held_gun(*w)) else {
            self.coop_host.fire.remove(&slot.0);
            return;
        };
        let due = match self.coop_host.fire.get_mut(&slot.0) {
            None => true,
            Some(left) => {
                *left -= dt;
                *left <= 0.0
            }
        };
        if due {
            self.coop_host.fire.insert(slot.0, FIRE_REPEAT);
            self.coop_note(NetEvent::WeaponFired { slot, weapon });
        }
    }

    /// The weapon in the hand of the player in `slot` whose trigger `input` holds down.
    fn trigger_on(&mut self, slot: PlayerSlot, input: &NetInput) -> Option<u16> {
        let info = self.player_info(slot)?;
        // T08-111: not while his own weapons are put down (a ride's guns go off then) or his hands are full (the key
        // throws the prop): nobody is to hear and see a gun that is not fired.
        let holds = input.buttons & held::FIRE != 0
            && info.alive
            && !self.seat_weapons_put_down(slot)
            && !self.as_player(slot, |s| s.hands_busy()).unwrap_or(false);
        info.held_weapon.filter(|_| holds)
    }

    /// The weapon whose trigger the player in `slot` holds down now, by the input the host has of him (T08-175).
    pub fn trigger_of(&mut self, slot: PlayerSlot) -> Option<u16> {
        let input = self.last_input(slot)?;
        self.trigger_on(slot, &input)
    }

    /// The player in `slot` has just fired `weapon` (T08-175): the guests hear and see it. Guests were told of the fire
    /// key, five times a second whatever the gun: a shotgun of another player went off several times for each of its shots.
    /// Nothing on a session that tells nobody. The guns whose trigger is one long sound are told of by the key still.
    pub fn coop_note_shot(&mut self, slot: PlayerSlot, weapon: u16) {
        if !self.coop_host.on || is_held_gun(weapon) {
            return;
        }
        let now = self.net_tick;
        // T08-187: by the weapon too, for each hand has one: a fast gun swallowed most shots of the one in the other hand.
        let last = self.coop_host.shot_at.get(&(slot.0, weapon));
        if last.is_some_and(|at| now.wrapping_sub(*at) < SHOT_GAP) {
            return;
        }
        self.coop_host.shot_at.insert((slot.0, weapon), now);
        self.coop_note(NetEvent::WeaponFired { slot, weapon });
    }

    /// The app of this host says when a weapon fires ([`Self::coop_note_shot`]).
    pub fn coop_shots_are_told(&mut self) {
        self.coop_host.shots_told = true;
    }

    /// T08-075: what the clients are to show of the camera the host last told.
    fn camera_now(&self) -> NetEvent {
        if let Some((entity, _)) = self.coop_host.camera_told
            && let Some(clip) = self.gameplay.camera_clip_name(entity)
        {
            NetEvent::CameraStarted {
                camera: entity.to_u64(),
                clip: clip.to_owned(),
            }
        } else {
            NetEvent::CameraEnded
        }
    }

    /// T08-077: the script clips that changed since the clients were last told.
    fn collect_clips(&mut self, made: &mut Vec<NetEvent>) {
        let gameplay = &self.gameplay;
        let told = &mut self.coop_host.clips_told;
        let mut changed = Vec::new();
        let ids: std::collections::BTreeSet<EntityId> = gameplay
            .net_clips_touched()
            .chain(told.keys().copied())
            .collect();
        for id in ids {
            let Some(key) = gameplay.net_clips_key(id) else {
                told.remove(&id);
                continue;
            };
            if told.get(&id) != Some(&key) {
                told.insert(id, key);
                changed.push(gameplay.net_clips(id));
            }
        }
        made.extend(events::pack_clips(changed).map(NetEvent::ScriptClips));
    }

    /// T08-077: the clips again, for a client that came in since (events before its first snapshot are dropped).
    fn retell_clips(&mut self) -> Vec<Vec<u8>> {
        let gameplay = &self.gameplay;
        let all: Vec<EntityId> = gameplay
            .net_clips_touched()
            .filter(|&id| gameplay.net_clips_worth_retelling(id))
            .collect();
        let from = self
            .coop_host
            .clips_next
            .map_or(0, |next| all.partition_point(|&id| id < next));
        let order = all[from..].iter().chain(&all[..from]);
        let mut packed = events::pack_clips(order.map(|&id| gameplay.net_clips(id)));
        let out: Vec<Vec<u8>> = packed
            .by_ref()
            .take(RETELL_CLIP_EVENTS)
            .map(|c| NetEvent::ScriptClips(c).encode())
            .collect();
        self.coop_host.clips_next = packed
            .next()
            .and_then(|c| c.first().map(|c| EntityId::from_u64(c.entity)));
        out
    }

    /// Reads what the world made and what changed into events (host with remote players only).
    pub(super) fn coop_collect(&mut self) {
        if !self.coop_host.on {
            return;
        }
        self.gather_fx();
        let tapped = self.gameplay.net_tap_take();
        let mut made = Vec::new();
        for (sound, slot) in &tapped.sounds {
            made.extend(NetEvent::from_sound(sound, *slot));
        }
        for v in tapped.voices {
            made.push(NetEvent::PuppetSound {
                entity: v.entity.to_u64(),
                params_path: v
                    .params_path
                    .map(|p| crate::model_clips::params_file(&p).to_owned()),
                scheme: v.scheme_id,
                at: v.position,
            });
        }
        made.extend(tapped.messages.into_iter().map(NetEvent::Say));
        made.extend(tapped.statics.into_iter().map(NetEvent::StaticSound));
        let speed = |fx: &crate::combat_fx::CombatFx| match fx {
            crate::combat_fx::CombatFx::Burst(b) => self.projectiles.burst_velocity(b.id),
            crate::combat_fx::CombatFx::Death(d) => self.gameplay.death_velocity(d.entity),
            _ => Vec3::ZERO,
        };
        for (fx, seat) in self.fx.take_tap() {
            made.extend(NetEvent::from_fx(&fx, seat.map(PlayerSlot), &speed));
        }
        // T08-093: what enemies appear in, and the beams that end in the air.
        for (event, seat) in tapped.effects {
            made.push(NetEvent::Effect {
                effect: event.effect,
                at: event.position,
                rotation: event.rotation,
                stretch: event.stretch,
                seat: seat.map(PlayerSlot),
            });
        }
        // Puppets hurt or dead.
        let mut now = BTreeMap::new();
        for (id, health, alive) in self.gameplay.net_puppet_states() {
            if let Some(&(before, was_alive)) = self.coop_host.puppets.get(&id)
                && was_alive
            {
                if !alive {
                    made.push(NetEvent::PuppetDied { id: id.to_u64() });
                } else if before - health >= 1.0 {
                    made.push(NetEvent::PuppetHit {
                        id: id.to_u64(),
                        heavy: before - health >= HEAVY_HIT,
                    });
                }
            }
            now.insert(id, (health, alive));
        }
        self.coop_host.puppets = now;
        // Players hurt, dead or back.
        for slot in self.seated() {
            // T08-079: taken every tick, so that no old hit gives a later one its direction.
            let from = self.take_remote_hit_direction(slot);
            let Some(i) = self.player_info(slot) else {
                continue;
            };
            if let Some(&(was_alive, before)) = self.coop_host.players.get(&slot.0) {
                if was_alive && !i.alive {
                    made.push(NetEvent::PlayerDied {
                        slot,
                        cause: self.death_cause(slot),
                    });
                } else if !was_alive && i.alive {
                    made.push(NetEvent::PlayerRespawned { slot });
                } else if i.alive && before - i.health >= 1.0 {
                    made.push(NetEvent::PlayerHurt {
                        slot,
                        amount: (before - i.health).min(f32::from(u16::MAX)) as u16,
                        from,
                    });
                }
            }
            self.coop_host.players.insert(slot.0, (i.alive, i.health));
        }
        if !self.coop_host.exit_told
            && let Some(path) = self.gameplay.activated_level_exit()
        {
            made.push(NetEvent::LevelExit(path.to_owned()));
            self.coop_host.exit_told = true;
        }
        // T09-269: the campaign's end (told once; the app takes the world's queue after the tick).
        if !self.coop_host.end_told
            && let Some(movie) = self.gameplay.pending_end_sequence()
        {
            made.push(NetEvent::CampaignEnd(movie.to_owned()));
            self.coop_host.end_told = true;
        }
        // T08-075: a script camera begins or ends (told once each; a clip the camera does not know has nothing to show).
        let camera = self
            .gameplay
            .current_camera()
            .filter(|c| c.clip_known)
            .map(|c| (c.entity, c.started_tick));
        if camera != self.coop_host.camera_told {
            let before = self.coop_host.camera_told;
            self.coop_host.camera_told = camera;
            let now = self.camera_now();
            // T08-081: an end before every change, so that a client tells a new play from the same one told again.
            if before.is_some() && now != NetEvent::CameraEnded {
                made.push(NetEvent::CameraEnded);
            }
            made.push(now);
        }
        // T08-076: the music, when a script or a fight changed what plays (the roster's turn tells it again).
        let music = self.gameplay.music_sync();
        if self.coop_host.music_told.as_ref() != Some(&music) {
            self.coop_host.music_told = Some(music.clone());
            made.push(NetEvent::Music(music));
        }
        // T09-775: the mission, when a script changed it (the roster's turn tells it again).
        let mission = self.gameplay.mission_sync();
        if self.coop_host.mission_told != mission {
            self.coop_host.mission_ever = true;
            self.coop_host.mission_told = mission.clone();
            made.push(NetEvent::Mission(mission));
        }
        self.collect_clips(&mut made);
        // T08-093: not what the only other player's own machine has shown.
        let others: Vec<_> = self
            .seated()
            .into_iter()
            .filter(|s| *s != self.local)
            .collect();
        for e in made {
            if others.iter().all(|s| e.shown_by() == Some(*s)) {
                continue;
            }
            self.coop_note(e);
        }
    }
}

impl CoopReplica for PlaySession {
    fn become_replica(&mut self, local: PlayerSlot) {
        self.gameplay.set_replica_mode(true);
        // T08-057: the copy a rebuild after a team wipe starts from (nothing has run yet).
        if self.level_boot.is_none() {
            self.level_boot = Some(Box::new(self.gameplay.clone()));
        }
        // T08-077: after the copy, so a rebuild starts them again.
        self.gameplay.replica_start_anims();
        // T12-027: a lost connection that came back seats the same session again.
        let feet = self.feet();
        let back = self.replica.take().and_then(|r| {
            let epoch = r.epoch;
            if r.applied > 0 {
                Some(CameBack { epoch, feet })
            } else {
                r.back
            }
        });
        self.replica = Some(ReplicaState {
            local,
            back,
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
    /// A direction, each part in 16 bits.
    fn dir(&mut self, v: Vec3) {
        for c in [v.x, v.y, v.z] {
            self.i16((c.clamp(-1.0, 1.0) * 32767.0).round() as i16);
        }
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
        self.u8(u8::from(p.grounded)
            | (u8::from(p.crouched) << 1)
            | (u8::from(p.hands_busy) << 2)
            | ((p.fell & 7) << 3));
        self.u32(p.inventory.owned);
        for a in p.inventory.ammo {
            self.u16(a);
        }
        for t in p.inventory.power_ups {
            self.u16(t);
        }
        // T08-055: the stats close the record, fixed in size.
        self.u32(p.kills);
        self.i64(p.score);
        self.u32(p.deaths);
        // T08-065: the left-hand weapon closes the record (255: none).
        self.u8(p.left_weapon.map_or(u8::MAX, |w| w.min(254) as u8));
        // T09-775: the lives.
        self.u16(p.lives.min(u32::from(u16::MAX)) as u16);
        self.u8(u8::from(p.out_of_lives));
        // T08-091: the ride, fixed in size (seat 255: none; ammunition 65535: no limit).
        self.u64(p.ride.map_or(0, |r| r.ride.to_u64()));
        self.u8(p.ride.map_or(u8::MAX, |r| r.seat.min(254)));
        self.u8(p.ride.map_or(0, |r| r.phase as u8));
        self.u16(p.ride.map_or(0, |r| r.elapsed));
        for left in p.ride.map_or([None; 2], |r| r.ammo) {
            self.u16(left.unwrap_or(u16::MAX));
        }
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
    /// A section of record slots: the count, for a partial snapshot the presence bitmap, then the
    /// records (an entity that is not present repeats the last one sent).
    fn slots(&mut self, slots: &[relevancy::Slot<'_>]) {
        self.u16(slots.len() as u16);
        let mut map = vec![0u8; slots.len().div_ceil(8)];
        for (i, s) in slots.iter().enumerate() {
            if s.present {
                map[i / 8] |= 1 << (i % 8);
            }
        }
        self.0.extend_from_slice(&map);
        for s in slots {
            self.0.extend_from_slice(s.record);
        }
    }
    fn puppet(&mut self, p: &PuppetNet) {
        self.u64(p.id.to_u64());
        self.u64(p.spawner.to_u64());
        self.u32(p.kind);
        self.pos(p.position);
        self.transform(&p.transform);
        self.f32(p.health);
        // T08-077: bits 2 to 4 say whether it burns and with how many flames ([`PuppetNet::burning`]); T09-103: bits 5
        // to 7 which player it looks at ([`PuppetNet::looks_at`]).
        self.u8(u8::from(p.alive)
            | (u8::from(p.hidden) << 1)
            | ((p.burning & 7) << 2)
            | ((p.looks_at & 7) << 5));
        // What its animation is about: the host's relevancy filter sees a change of it.
        self.u8(p.intent as u8);
    }
    fn body(&mut self, b: &BodyNet) {
        self.u64(b.id.to_u64());
        self.u64(b.spawner.to_u64());
        self.pos(b.position);
        self.transform(&b.transform);
        // Bit 2 says a "taken" mask follows (T09-052): an item nobody took costs nothing.
        self.u8(u8::from(b.destroyed)
            | (u8::from(b.made_as.is_some()) << 1)
            | (u8::from(b.taken != 0) << 2));
        if let Some((class, model)) = &b.made_as {
            self.string(class);
            self.string(model.as_deref().unwrap_or(""));
        }
        if b.taken != 0 {
            self.u8(b.taken);
        }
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
    /// A number of an event that only shapes what is seen or heard: kept within reason.
    fn size(&mut self) -> Option<f32> {
        Some(self.f32()?.clamp(-1.0e9, 1.0e9))
    }
    fn pos(&mut self) -> Option<Vec3> {
        Some(Vec3::new(
            unquantize(self.i32()?),
            unquantize(self.i32()?),
            unquantize(self.i32()?),
        ))
    }
    fn dir(&mut self) -> Option<Vec3> {
        let v = Vec3::new(
            f32::from(self.i16()?) / 32767.0,
            f32::from(self.i16()?) / 32767.0,
            f32::from(self.i16()?) / 32767.0,
        );
        Some(v.try_normalize().unwrap_or(v))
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
        let velocity = Vec3::new(self.f32()?, self.f32()?, self.f32()?)
            .clamp(Vec3::splat(-MAX_SPEED), Vec3::splat(MAX_SPEED));
        let flags = self.u8()?;
        let mut inventory = InventoryNet {
            owned: self.u32()?,
            ..InventoryNet::default()
        };
        for a in &mut inventory.ammo {
            *a = self.u16()?;
        }
        for t in &mut inventory.power_ups {
            *t = self.u16()?;
        }
        let kills = self.u32()?;
        let score = self.i64()?;
        let deaths = self.u32()?;
        let left_weapon = Some(self.u8()?).filter(|w| *w != u8::MAX).map(u16::from);
        let lives = u32::from(self.u16()?);
        let out_of_lives = self.u8()? != 0;
        let ride = EntityId::from_u64(self.u64()?);
        let seat = self.u8()?;
        let phase = match self.u8()? {
            1 => RidePhase::Entering,
            2 => RidePhase::Exiting,
            _ => RidePhase::Seated,
        };
        let elapsed = self.u16()?;
        let mut ammo = [None; 2];
        for left in &mut ammo {
            *left = Some(self.u16()?).filter(|n| *n != u16::MAX);
        }
        let ride = (seat != u8::MAX).then_some(RideNet {
            ride,
            seat,
            phase,
            elapsed,
            ammo,
        });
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
            hands_busy: flags & 4 != 0,
            fell: (flags >> 3) & 7,
            inventory,
            kills,
            score,
            deaths,
            left_weapon,
            lives,
            out_of_lives,
            ride,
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
            burning: (flags >> 2) & 7,
            looks_at: flags >> 5,
            tools: Vec::new(),
            gun: 0,
            urgent: false,
            boss: false,
        })
    }
    fn body(&mut self) -> Option<BodyNet> {
        let id = EntityId::from_u64(self.u64()?);
        let spawner = EntityId::from_u64(self.u64()?);
        let position = self.pos()?;
        let transform = self.transform()?;
        let flags = self.u8()?;
        let made_as = if flags & 2 != 0 {
            let short = |name: &String| name.len() <= MAX_SNAPSHOT_NAME;
            let class = self.string().filter(short)?;
            let model = self.string().filter(short)?;
            Some((class, (!model.is_empty()).then_some(model)))
        } else {
            None
        };
        let taken = if flags & 4 != 0 { self.u8()? } else { 0 };
        Some(BodyNet {
            id,
            spawner,
            position,
            transform,
            destroyed: flags & 1 != 0,
            made_as,
            taken,
        })
    }
}

#[cfg(test)]
#[path = "coop_replication_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "coop_pickups_tests.rs"]
mod pickups_tests;

#[cfg(test)]
#[path = "coop_local_hits_tests.rs"]
mod local_hits_tests;

#[cfg(test)]
#[path = "coop_hardening_tests.rs"]
mod hardening_tests;

#[cfg(test)]
#[path = "coop_parts_tests.rs"]
mod parts_tests;
