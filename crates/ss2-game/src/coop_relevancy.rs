//! Which entities a client is told about, and how many bytes (T08-051).
//!
//! A horde fight has hundreds of puppets, but a client needs only the ones near the players at
//! full rate. A host keeps, per client, what it last sent of every puppet, item and prop
//! ([`ViewerState`]). Each snapshot after the first (which is whole) is **partial**: it carries
//! only the records that must or may go, and a record that is not there means "unchanged", never
//! "gone"; what is gone is named in a destroyed list.
//!
//! **Classes** (by the distance to the nearest player, in metres, and what the entity does):
//! *always*: a boss, one that shoots, hits or plays a script, one that is hit down or dead, one
//! within [`Budget::always_m`] of any player; sent whenever it changed. *Near*
//! (within [`Budget::near_m`]): sent whenever it changed, but dropped before anything *always*
//! when the budget is short. *Far*: sent when it changed, every [`Budget::far_every`]th snapshot
//! (spread over ids). An entity that did not change is not sent at all (a sleeping puppet costs
//! nothing), except as a low-priority refresh every [`Budget::refresh`] snapshots, which also
//! heals a lost snapshot.
//!
//! **Budget.** [`Budget::cap_bytes`] bounds a client's whole payload. What *must* go (new ones
//! and *always* ones) goes even over the cap (the cap is soft only for those); the rest is taken
//! by priority until the cap is reached: first what waited [`Budget::max_skip`] snapshots or
//! more (the starvation guard, best effort), then by class, time since sent, how far it moved
//! and distance. When what must go fills the cap alone, the rest still gets [`Budget::may_floor`]
//! bytes (T08-118), so that a crowd round the players cannot keep everything else from arriving.
//! One that attacks counts as *always* only within [`Budget::near_m`] of a player, a boss or a
//! dead one anywhere.
//!
//! **Acknowledgements** (T08-056). The app tells the session which snapshots each client
//! confirmed ([`CoopViews::set_client_ack`]). An entity counts as *had* once the snapshot it was
//! last sent in is confirmed; a changed entity is sent as above, an unchanged one that was sent
//! but not confirmed within [`Budget::resend_lag`] snapshots is sent again (a lost snapshot), and
//! a *had* one is only refreshed every [`Budget::ack_refresh`] snapshots. A client whose
//! confirmations stop for [`Budget::whole_lag`] snapshots gets a whole snapshot. The first
//! snapshot of a client, after a join, a pause of the confirmations or a world made again, is whole,
//! and so are all after it until one is confirmed (T08-081, T08-125): a partial one never names what
//! was gone before it. Without acknowledgements (a link that cannot tell) the old blind pattern
//! runs: repeat a change three times, refresh every [`Budget::refresh`].
//!
//! **Screen cone.** A far entity within [`Budget::cone_m`] of a player and within the player's
//! view direction counts as near. Corpses and projectiles beyond [`Budget::reach_m`] of every
//! player are left out of a partial snapshot.
//!
//! **Layout** (stable slots, snapshot VERSION 3). A partial snapshot has one slot per entity of
//! the host's list (id order) in each section: a presence bitmap, then every record, where an
//! entity not sent now repeats the record last sent to that client. Between two snapshots a
//! slot that did not change is byte-identical, so the XOR delta against the acknowledged
//! snapshot is zero there (a skipped far puppet costs nothing); the cap counts the records that
//! are *present* (what a delta carries), not the repeated ones.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use ss2_core::math::Vec3;
use ss2_sim::EntityId;

use super::{PlayerNet, Writer};
use crate::entities::replica::WorldNet;

/// The knobs of the filter and the budget.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Budget {
    /// The payload size a client's snapshot should stay under, bytes.
    pub cap_bytes: usize,
    /// T08-118: what is left for the entities that may wait when the ones that must go (new ones, those within
    /// [`Self::always_m`], bosses) alone fill the cap: the cap is passed by this much, so that a crowd round the players
    /// cannot keep everything else from reaching the client for good (bytes).
    pub may_floor: usize,
    /// Within this distance of any player, an entity is always sent when it changed (metres).
    pub always_m: f32,
    /// Within this distance, it is sent every snapshot while the budget allows (metres).
    pub near_m: f32,
    /// A far entity is sent every this many snapshots.
    pub far_every: u32,
    /// No changed entity waits longer than this many snapshots.
    pub max_skip: u32,
    /// Without acknowledgements: an unchanged entity is told again after this many snapshots.
    pub refresh: u32,
    /// With acknowledgements: a confirmed entity is told again after this many snapshots (safety).
    pub ack_refresh: u32,
    /// With acknowledgements: an entity sent and not confirmed is sent again after this many.
    pub resend_lag: u32,
    /// With acknowledgements: a client whose confirmations stopped this many snapshots ago gets a
    /// whole snapshot (1.5 s at 30 Hz).
    pub whole_lag: u32,
    /// A far entity within this distance and in a player's view counts as near (metres).
    pub cone_m: f32,
    /// The cosine of the half angle of that view cone.
    pub cone_cos: f32,
    /// Corpses and projectiles farther than this from every player are left out of a partial
    /// snapshot (metres).
    pub reach_m: f32,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            cap_bytes: 6000,
            may_floor: 1500,
            always_m: 35.0,
            near_m: 80.0,
            far_every: 4,
            max_skip: 8,
            refresh: 32,
            ack_refresh: 120,
            resend_lag: 6,
            whole_lag: 45,
            cone_m: 150.0,
            cone_cos: 0.64,
            reach_m: 150.0,
        }
    }
}

/// How long a destroyed id stays in the list, snapshots (a client that missed more is resynced).
const DESTROYED_KEEP: u32 = 60;

/// How many snapshots back the host remembers which tick each was sent under.
const TICK_HISTORY: usize = 160;

/// What the host last did for one client, for the diagnostics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BudgetStats {
    /// The cost of the last snapshot, bytes: its overhead and the records that are present.
    pub bytes: usize,
    /// The entities in it.
    pub sent: usize,
    /// The entities left out for the cap.
    pub dropped: usize,
    /// The entities that went over the cap because they had to.
    pub forced: usize,
}

/// T08-118, for tools: what the filter made of one watched entity in the last snapshot made for a client.
#[derive(Clone, Debug, PartialEq)]
pub struct Verdict {
    /// The snapshot (the client's own count).
    pub snap: u32,
    /// Whether the client had been sent the entity before.
    pub known: bool,
    /// Whether its record differs from the one last sent.
    pub changed: bool,
    /// Snapshots since the last one that carried it.
    pub age: u32,
    /// "always", "near" or "far".
    pub class: &'static str,
    /// What the filter wanted: `None` waits, otherwise whether it must go and with what score.
    pub wanted: Option<(bool, f32)>,
    /// Whether the record went into the snapshot.
    pub chosen: bool,
    /// What the records that must go cost, and what the cap left for them.
    pub forced_bytes: usize,
    pub pool_bytes: usize,
}

/// The per-client memory of the host, behind [`crate::play::PlaySession`].
#[derive(Debug, Default)]
pub struct CoopViews {
    /// The knobs, for every client.
    pub config: Budget,
    viewers: BTreeMap<u8, ViewerState>,
    /// T08-118: the entity a tool watches for each client; it survives a client being started over.
    watches: BTreeMap<u8, EntityId>,
}

impl CoopViews {
    /// Forget every viewer: the next snapshot of each is whole (T08-057).
    pub fn resync_all(&mut self) {
        for v in self.viewers.values_mut() {
            v.restart();
        }
    }

    /// Forget `slot`: its next snapshot is whole.
    pub fn resync(&mut self, slot: u8) {
        self.viewers.remove(&slot);
    }

    /// The numbers of the last snapshot made for `slot`.
    #[must_use]
    pub fn stats(&self, slot: u8) -> Option<BudgetStats> {
        self.viewers.get(&slot).map(|v| v.stats)
    }

    /// For tools (T08-116): in which snapshot `slot`'s client was last sent the record of `id`, whether it confirmed that
    /// one, and the number of the latest snapshot made for it.
    #[must_use]
    pub fn sent_in(&self, slot: u8, id: EntityId) -> Option<(Option<u32>, bool, u32)> {
        let v = self.viewers.get(&slot)?;
        let sent = v.sent.get(&id).map(|s| s.snap);
        Some((sent, sent.is_some_and(|s| v.had(s)), v.snap))
    }

    /// For tools (T08-118): the filter writes down what it makes of `id` for `slot` in every snapshot from now on.
    pub fn watch(&mut self, slot: u8, id: Option<EntityId>) {
        match id {
            Some(id) => {
                self.watches.insert(slot, id);
            }
            None => {
                self.watches.remove(&slot);
            }
        }
        if let Some(v) = self.viewers.get_mut(&slot) {
            v.watch = id;
            v.verdict = None;
        }
    }

    /// For tools (T08-118): how the host keeps the confirmations of `slot`, in a line.
    #[must_use]
    pub fn ack_state(&self, slot: u8) -> String {
        self.viewers.get(&slot).map_or_else(
            || "no viewer".to_string(),
            |v| {
                format!(
                    "snapshot {} started {} ack_mode {} ack_seen {} last_ack {} confirmed {} pending_tick {}",
                    v.snap,
                    v.started,
                    v.ack_mode,
                    v.ack_seen,
                    v.last_ack_snap,
                    v.acked.len(),
                    v.pending_tick
                )
            },
        )
    }

    /// For tools (T08-118): what the filter made of the watched entity in the last snapshot made for `slot`.
    #[must_use]
    pub fn verdict(&self, slot: u8) -> Option<Verdict> {
        self.viewers.get(&slot)?.verdict.clone()
    }

    /// The smoothed parts of the snapshots sent to `slot` (T08-018b).
    #[must_use]
    pub fn parts(&self, slot: u8) -> Option<super::parts::PartsAverage> {
        self.viewers
            .get(&slot)
            .map(|v| v.parts)
            .filter(super::parts::PartsAverage::seen)
    }

    /// The client in `slot` confirmed the snapshots of these host ticks; the next snapshot is sent
    /// under `send_tick` (T08-056).
    pub fn set_client_ack(&mut self, slot: u8, send_tick: u32, acked_ticks: &[u32]) {
        self.viewers
            .entry(slot)
            .or_default()
            .note_acks(send_tick, acked_ticks);
    }

    pub(super) fn viewer(&mut self, slot: u8) -> (Budget, &mut ViewerState) {
        let watch = self.watches.get(&slot).copied();
        let v = self.viewers.entry(slot).or_default();
        v.watch = watch;
        (self.config, v)
    }
}

#[derive(Debug)]
struct Sent {
    snap: u32,
    /// The snapshot in which the record last differed from the one before.
    changed_at: u32,
    record: Vec<u8>,
    /// The animation blob that goes with a puppet record (empty for the others).
    blob: Vec<u8>,
    pos: Vec3,
}

/// What the host sent one client.
#[derive(Debug, Default)]
pub struct ViewerState {
    snap: u32,
    started: bool,
    sent: BTreeMap<EntityId, Sent>,
    roster: BTreeSet<EntityId>,
    destroyed: Vec<(EntityId, u32)>,
    stats: BudgetStats,
    /// T08-018b: the bytes of each part of the snapshots sent, averaged.
    pub(super) parts: super::parts::PartsAverage,
    /// Whether the app tells which snapshots the client confirmed.
    ack_mode: bool,
    /// The host tick the coming snapshot is sent under.
    pending_tick: u32,
    /// The host tick of each of the last snapshots, by snapshot number.
    snap_ticks: VecDeque<(u32, u32)>,
    /// The snapshot numbers the client confirmed.
    acked: BTreeSet<u32>,
    last_ack_snap: u32,
    ack_seen: bool,
    /// T08-118: the entity a tool watches, and what was made of it in the last snapshot.
    watch: Option<EntityId>,
    verdict: Option<Verdict>,
}

/// One entity's place in a section of a partial snapshot. The bytes are borrowed (T08-146): from the viewer's memory of
/// what it was last sent, or from the tick's fresh bytes.
#[derive(Debug, Default, Clone, Copy)]
pub struct Slot<'a> {
    /// Whether the record is new (the replica applies it) or a repeat of the last one sent.
    pub present: bool,
    /// The fixed-size record.
    pub record: &'a [u8],
    /// The animation blob that goes with it (puppets).
    pub blob: &'a [u8],
}

/// What goes into one partial snapshot: a slot for every entity of the host's lists.
#[derive(Debug, Default)]
pub struct Selected<'a> {
    pub puppets: Vec<Slot<'a>>,
    pub items: Vec<Slot<'a>>,
    pub props: Vec<Slot<'a>>,
    pub destroyed: Vec<EntityId>,
    /// Corpses and projectiles beyond this from every player are left out.
    pub reach_m: Option<f32>,
}

/// What [`ViewerState::select`] chose: which entity of each list goes in this snapshot, and what is gone. The slots are
/// made of it by [`ViewerState::selected`].
#[derive(Debug)]
pub(super) struct Picked {
    present: [Vec<bool>; 3],
    destroyed: Vec<EntityId>,
    reach_m: f32,
}

/// The slots of one section: the entity's fresh record where it is `present`, else what was last sent, else the fresh one.
fn slots_of<'a>(
    sent: &'a BTreeMap<EntityId, Sent>,
    ids: impl Iterator<Item = EntityId>,
    fresh: &'a [(Vec<u8>, Vec<u8>)],
    present: &[bool],
) -> Vec<Slot<'a>> {
    ids.zip(fresh)
        .zip(present)
        .map(|((id, (record, blob)), &present)| {
            let (record, blob) = sent
                .get(&id)
                .map_or((record, blob), |s| (&s.record, &s.blob));
            Slot {
                present,
                record,
                blob,
            }
        })
        .collect()
}

impl Selected<'_> {
    /// What the present records cost on the wire (the part a delta carries).
    #[must_use]
    pub fn present_bytes(&self) -> usize {
        [&self.puppets, &self.items, &self.props]
            .into_iter()
            .flatten()
            .filter(|s| s.present)
            .map(|s| s.record.len() + s.blob.len() + 4)
            .sum()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Far,
    Near,
    Always,
}

struct Cand {
    kind: u8,
    idx: usize,
    id: EntityId,
    pos: Vec3,
    cost: usize,
    score: f32,
    changed_at: u32,
}

/// Without acknowledgements: an entity that stopped changing is told again every this many snapshots...
const REPEAT_EVERY: u32 = 3;
/// ... for this many snapshots after its last change.
const REPEAT_FOR: u32 = 13;

/// What an entity that waited past [`Budget::max_skip`] gets on top of its score: it goes before
/// every other candidate, but the cap still holds (only *always* ones and new ones are forced).
fn overdue(age: u32, cfg: &Budget) -> f32 {
    if age >= cfg.max_skip { 5_000.0 } else { 0.0 }
}

/// Whether `at` is within `cfg.cone_m` of `p` and within its view cone.
pub(super) fn in_cone(p: &PlayerNet, at: Vec3, cfg: &Budget) -> bool {
    let d = at - p.feet;
    let flat = (d.x * d.x + d.z * d.z).sqrt();
    if flat < 0.001 {
        return true;
    }
    if d.length() > cfg.cone_m {
        return false;
    }
    let fwd = (-p.yaw.sin(), -p.yaw.cos());
    (d.x * fwd.0 + d.z * fwd.1) / flat >= cfg.cone_cos
}

/// Whether `at` is within `radius` of any of `players`.
#[must_use]
pub fn near_any(players: &[PlayerNet], at: Vec3, radius: f32) -> bool {
    players.is_empty() || players.iter().any(|p| (p.feet - at).length() <= radius)
}

/// The bytes of every entity of the world as they are written this tick: the same for every viewer, so made once for all
/// of them (T08-119).
#[derive(Default)]
pub struct Fresh {
    pub(super) puppets: Vec<(Vec<u8>, Vec<u8>)>,
    pub(super) items: Vec<(Vec<u8>, Vec<u8>)>,
    pub(super) props: Vec<(Vec<u8>, Vec<u8>)>,
}

impl Fresh {
    /// The bytes of every entity of `net`.
    pub(super) fn of(net: &WorldNet) -> Self {
        Self {
            puppets: net.puppets.iter().map(puppet_bytes).collect(),
            items: net.items.iter().map(body_bytes).collect(),
            props: net.props.iter().map(body_bytes).collect(),
        }
    }
}

pub(super) fn puppet_bytes(p: &crate::entities::replica::PuppetNet) -> (Vec<u8>, Vec<u8>) {
    let mut w = Writer::default();
    w.puppet(p);
    // T08-089: its tools and its gun only for one that has any: most of a crowd have not.
    let blob = if p.tools.is_empty() && p.gun == 0 {
        rmp_serde::to_vec(&(p.intent, &p.locomotion))
    } else {
        rmp_serde::to_vec(&(p.intent, &p.locomotion, &p.tools, p.gun))
    }
    .unwrap_or_default();
    (w.0, blob)
}

pub(super) fn body_bytes(b: &crate::entities::replica::BodyNet) -> (Vec<u8>, Vec<u8>) {
    let mut w = Writer::default();
    w.body(b);
    (w.0, Vec::new())
}

impl ViewerState {
    /// Whether the next snapshot is the first (whole) one.
    pub(super) fn is_new(&self) -> bool {
        !self.started
    }

    /// Records which snapshots the client confirmed (T08-056).
    fn note_acks(&mut self, send_tick: u32, acked_ticks: &[u32]) {
        self.ack_mode = true;
        self.pending_tick = send_tick;
        for t in acked_ticks {
            if let Some((snap, _)) = self.snap_ticks.iter().find(|(_, tk)| tk == t) {
                self.acked.insert(*snap);
                self.last_ack_snap = self.last_ack_snap.max(*snap);
                self.ack_seen = true;
            }
        }
        let floor = self.snap.saturating_sub(TICK_HISTORY as u32 * 2);
        self.acked.retain(|s| *s >= floor);
    }

    /// Whether the client's confirmations stopped so long ago that it gets a whole snapshot.
    pub(super) fn lagging(&self, cfg: &Budget) -> bool {
        self.started
            && self.ack_mode
            && self.ack_seen
            && self.snap.saturating_sub(self.last_ack_snap) > cfg.whole_lag
    }

    /// Forgets what was sent (the next snapshot is whole) but keeps the acknowledgement mode.
    pub(super) fn restart(&mut self) {
        *self = Self {
            ack_mode: self.ack_mode,
            pending_tick: self.pending_tick,
            ..Self::default()
        };
    }

    fn note_snapshot(&mut self) {
        self.snap_ticks.push_back((self.snap, self.pending_tick));
        while self.snap_ticks.len() > TICK_HISTORY {
            self.snap_ticks.pop_front();
        }
    }

    /// Whether the client has the record sent in snapshot `snap`.
    fn had(&self, snap: u32) -> bool {
        self.acked.contains(&snap)
    }

    /// The first snapshot goes whole: remember all of it.
    pub(super) fn begin(&mut self, net: &WorldNet, fresh: &Fresh) {
        self.started = true;
        self.snap = 1;
        self.sent.clear();
        self.roster.clear();
        self.destroyed.clear();
        self.snap_ticks.clear();
        self.acked.clear();
        self.last_ack_snap = 0;
        self.ack_seen = false;
        self.note_snapshot();
        let now = self.snap;
        for (p, (record, blob)) in net.puppets.iter().zip(&fresh.puppets) {
            self.sent.insert(
                p.id,
                Sent {
                    snap: now,
                    changed_at: now,
                    record: record.clone(),
                    blob: blob.clone(),
                    pos: p.position,
                },
            );
            self.roster.insert(p.id);
        }
        let bodies = fresh.items.iter().chain(&fresh.props);
        for (b, (record, blob)) in net.items.iter().chain(&net.props).zip(bodies) {
            self.sent.insert(
                b.id,
                Sent {
                    snap: now,
                    changed_at: now,
                    record: record.clone(),
                    blob: blob.clone(),
                    pos: b.position,
                },
            );
        }
        self.roster.extend(net.items.iter().map(|b| b.id));
        self.stats = BudgetStats {
            sent: net.puppets.len() + net.items.len() + net.props.len(),
            ..BudgetStats::default()
        };
    }

    /// T08-081: whether the client, which confirms snapshots, has confirmed none since it was started (over): a join, a
    /// pause of its confirmations, a world made again.
    pub(super) fn unconfirmed(&self) -> bool {
        self.started && self.ack_mode && !self.ack_seen
    }

    /// T08-081: one more whole snapshot: counted as the next one, everything in it as sent.
    pub(super) fn repeat_whole(&mut self, net: &WorldNet, fresh: &Fresh) {
        // Keeps the destroyed list: an earlier whole one may be the only one that arrives.
        self.advance(net);
        let now = self.snap;
        let all = net
            .puppets
            .iter()
            .zip(&fresh.puppets)
            .map(|(p, bytes)| (p.id, bytes, p.position));
        let bodies = net
            .items
            .iter()
            .chain(&net.props)
            .zip(fresh.items.iter().chain(&fresh.props))
            .map(|(b, bytes)| (b.id, bytes, b.position));
        for (id, (record, blob), pos) in all.chain(bodies) {
            self.sent.insert(
                id,
                Sent {
                    snap: now,
                    changed_at: now,
                    record: record.clone(),
                    blob: blob.clone(),
                    pos,
                },
            );
        }
        self.stats = BudgetStats {
            sent: net.puppets.len() + net.items.len() + net.props.len(),
            ..BudgetStats::default()
        };
    }

    /// Starts the next partial snapshot: counts it, and works out what is gone since the last.
    pub(super) fn advance(&mut self, net: &WorldNet) -> Vec<EntityId> {
        self.snap += 1;
        self.note_snapshot();
        let now = self.snap;
        let ids = || {
            net.puppets
                .iter()
                .map(|p| p.id)
                .chain(net.items.iter().map(|b| b.id))
        };
        // T08-146: the roster is made again only when it differs (ids are unique, so as many, all known, is the same set).
        let same = self.roster.len() == net.puppets.len() + net.items.len()
            && ids().all(|id| self.roster.contains(&id));
        if !same {
            let current: BTreeSet<EntityId> = ids().collect();
            for id in self.roster.difference(&current) {
                self.destroyed.push((*id, now));
                self.sent.remove(id);
            }
            self.roster = current;
        }
        self.destroyed
            .retain(|(_, at)| now.saturating_sub(*at) < DESTROYED_KEEP);
        self.destroyed.iter().map(|(id, _)| *id).collect()
    }

    /// Chooses what goes into this snapshot (after [`Self::advance`]) within the budget
    /// `pool_bytes` (the cap less what the rest of the snapshot takes). What is chosen is remembered as sent; the
    /// slots to write are made of it by [`Self::selected`].
    ///
    /// T08-146: nothing is copied before it is known to go. The fresh bytes of an entity are read in place (compared with
    /// what was last sent by reference, their lengths counted), and only a chosen one is copied, into the buffers its
    /// last record already has. The entities that may wait are put in order only when they do not all fit.
    pub(super) fn select(
        &mut self,
        cfg: &Budget,
        net: &WorldNet,
        fresh: &Fresh,
        players: &[PlayerNet],
        pool_bytes: usize,
        destroyed: Vec<EntityId>,
    ) -> Picked {
        let now = self.snap;
        let mut must: Vec<Cand> = Vec::new();
        let mut may: Vec<Cand> = Vec::new();
        let dist_of = |at: Vec3| {
            players
                .iter()
                .map(|p| (p.feet - at).length())
                .fold(f32::INFINITY, f32::min)
        };
        let ack_mode = self.ack_mode;
        let watching = self.watch;
        let mut watched: Option<Verdict> = None;
        let mut consider = |kind: u8,
                            idx: usize,
                            id: EntityId,
                            pos: Vec3,
                            record: &[u8],
                            blob: &[u8],
                            extra: usize,
                            urgent: bool,
                            boss: bool| {
            let prev = self.sent.get(&id);
            let age = prev.map_or(u32::MAX, |s| now.saturating_sub(s.snap));
            let changed = prev.is_none_or(|s| s.record != record);
            // How far and in what class: asked only where it matters (a settled one that is not due needs neither).
            let measure = || {
                let dist = if players.is_empty() {
                    0.0
                } else {
                    dist_of(pos)
                };
                // T08-118: one that attacks is told at every snapshot only while a player is near enough to see or feel it:
                // 150 attackers of a wave, all over a level, took the whole cap and left what was near and changing, or
                // new, waiting for half a minute.
                let class = if boss || dist < cfg.always_m || (urgent && dist < cfg.near_m) {
                    Class::Always
                } else if dist < cfg.near_m || players.iter().any(|p| in_cone(p, pos, cfg)) {
                    Class::Near
                } else {
                    Class::Far
                };
                (dist, class)
            };
            let urgency = |dist: f32| {
                let moved = prev.map_or(0.0, |s| (s.pos - pos).length());
                age.min(64) as f32 * 4.0 + moved.min(10.0) * 3.0 - dist * 0.05
            };
            let changed_at = match prev {
                Some(s) if !changed => s.changed_at,
                _ => now,
            };
            let mut class_seen = None;
            let wanted: Option<(bool, f32)> = if let Some(s) = prev
                && !changed
            {
                if ack_mode {
                    // Exact: what the client confirmed is not told again (but rarely, as a
                    // safety); what was sent and not confirmed is told again once it is late.
                    if self.had(s.snap) {
                        (age >= cfg.ack_refresh).then(|| (false, 1.0 + urgency(measure().0)))
                    } else if age > cfg.resend_lag {
                        Some((false, 50.0 + urgency(measure().0)))
                    } else {
                        None
                    }
                } else {
                    // The snapshots are not acknowledged here, a lost one would leave the
                    // replica wrong for good: the last change is told again a few times, then
                    // rarely.
                    let repeat = now.saturating_sub(changed_at) < REPEAT_FOR && age >= REPEAT_EVERY;
                    if repeat {
                        Some((false, 50.0 + urgency(measure().0)))
                    } else if age >= cfg.refresh {
                        Some((false, 1.0 + urgency(measure().0)))
                    } else {
                        None
                    }
                }
            } else if prev.is_none() {
                Some((true, 0.0))
            } else {
                let (dist, class) = measure();
                class_seen = Some(class);
                let urgency = urgency(dist);
                match class {
                    Class::Always => Some((true, 0.0)),
                    Class::Near => Some((false, 20_000.0 + urgency + overdue(age, cfg))),
                    Class::Far => {
                        let turn = (id.to_u64().wrapping_add(u64::from(now)))
                            % u64::from(cfg.far_every.max(1))
                            == 0;
                        if !turn && age < cfg.far_every {
                            None
                        } else {
                            Some((false, 10.0 + urgency + overdue(age, cfg)))
                        }
                    }
                }
            };
            if watching == Some(id) {
                let class = class_seen.unwrap_or_else(|| measure().1);
                watched = Some(Verdict {
                    snap: now,
                    known: prev.is_some(),
                    changed,
                    age: if age == u32::MAX { 0 } else { age },
                    class: match class {
                        Class::Always => "always",
                        Class::Near => "near",
                        Class::Far => "far",
                    },
                    wanted,
                    chosen: false,
                    forced_bytes: 0,
                    pool_bytes: 0,
                });
            }
            let Some((is_must, score)) = wanted else {
                return;
            };
            let cand = Cand {
                kind,
                idx,
                id,
                pos,
                cost: record.len() + blob.len() + extra,
                score,
                changed_at,
            };
            if is_must {
                must.push(cand);
            } else {
                may.push(cand);
            }
        };
        // The fresh bytes of every entity, kept for the slots (the same for every viewer: made once, T08-119).
        let (fresh_p, fresh_i, fresh_r) = (&fresh.puppets, &fresh.items, &fresh.props);
        for (idx, (p, (record, blob))) in net.puppets.iter().zip(fresh_p).enumerate() {
            consider(
                0,
                idx,
                p.id,
                p.position,
                record,
                blob,
                4,
                p.urgent,
                p.boss || !p.alive,
            );
        }
        for (kind, list, fresh) in [(1, &net.items, fresh_i), (2, &net.props, fresh_r)] {
            for (i, (b, (record, blob))) in list.iter().zip(fresh).enumerate() {
                consider(kind, i, b.id, b.position, record, blob, 0, false, false);
            }
        }
        let forced = must.len();
        let mut used: usize = must.iter().map(|c| c.cost).sum();
        let forced_bytes = used;
        let mut chosen = must;
        let mut dropped = 0;
        // T08-118: the others get what the pool has left, and at least `may_floor` bytes whatever must go: they wait their
        // turn by their scores, but they come. The larger of the two is continuous: there is no edge just under the pool
        // where the room is a few bytes while a little more forced bytes would give the floor.
        let mut room = pool_bytes.saturating_sub(used).max(cfg.may_floor);
        let may_cost: usize = may.iter().map(|c| c.cost).sum();
        if may_cost <= room {
            // All fit, whatever the order: nothing is put in order.
            used += may_cost;
            chosen.append(&mut may);
        } else {
            // By score, then id, then place in the lists: a total order, which is the one the sort kept when it was stable.
            may.sort_unstable_by(|a, b| {
                b.score
                    .total_cmp(&a.score)
                    .then(a.id.cmp(&b.id))
                    .then((a.kind, a.idx).cmp(&(b.kind, b.idx)))
            });
            for c in may {
                if c.cost <= room {
                    room -= c.cost;
                    used += c.cost;
                    chosen.push(c);
                } else {
                    dropped += 1;
                }
            }
        }
        let sent = chosen.len();
        if let Some(v) = watched.as_mut() {
            v.chosen = chosen.iter().any(|c| Some(c.id) == watching);
            v.forced_bytes = forced_bytes;
            v.pool_bytes = pool_bytes;
        }
        self.verdict = watched;
        let mut present = [
            vec![false; net.puppets.len()],
            vec![false; net.items.len()],
            vec![false; net.props.len()],
        ];
        for c in chosen {
            present[usize::from(c.kind)][c.idx] = true;
            let (record, blob) = &[fresh_p, fresh_i, fresh_r][usize::from(c.kind)][c.idx];
            // What was sent before keeps its buffers.
            match self.sent.entry(c.id) {
                Entry::Occupied(e) => {
                    let s = e.into_mut();
                    s.snap = now;
                    s.changed_at = c.changed_at;
                    s.record.clone_from(record);
                    s.blob.clone_from(blob);
                    s.pos = c.pos;
                }
                Entry::Vacant(e) => {
                    e.insert(Sent {
                        snap: now,
                        changed_at: c.changed_at,
                        record: record.clone(),
                        blob: blob.clone(),
                        pos: c.pos,
                    });
                }
            }
        }
        self.stats = BudgetStats {
            bytes: 0,
            sent,
            dropped,
            forced: if used > pool_bytes { forced } else { 0 },
        };
        Picked {
            present,
            destroyed,
            reach_m: cfg.reach_m,
        }
    }

    /// The slots of a partial snapshot, one per entity of the host's lists: the fresh record where `picked` has it
    /// present, else what was last sent (after [`Self::select`], which remembered what it chose). They borrow the bytes
    /// where they are.
    pub(super) fn selected<'a>(
        &'a self,
        picked: Picked,
        net: &WorldNet,
        fresh: &'a Fresh,
    ) -> Selected<'a> {
        let [p, i, r] = &picked.present;
        Selected {
            puppets: slots_of(
                &self.sent,
                net.puppets.iter().map(|p| p.id),
                &fresh.puppets,
                p,
            ),
            items: slots_of(&self.sent, net.items.iter().map(|b| b.id), &fresh.items, i),
            props: slots_of(&self.sent, net.props.iter().map(|b| b.id), &fresh.props, r),
            destroyed: picked.destroyed,
            reach_m: Some(picked.reach_m),
        }
    }

    pub(super) fn note_bytes(&mut self, bytes: usize) {
        self.stats.bytes = bytes;
    }
}

#[cfg(test)]
#[path = "coop_relevancy_tests.rs"]
mod tests;
