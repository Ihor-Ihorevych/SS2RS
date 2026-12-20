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
//! and distance.
//!
//! **Layout.** Records are sorted by id and keep their size, so a puppet that is skipped moves
//! nothing before it by more than its own record; the XOR delta against the acknowledged
//! snapshot stays small for the steady near set. **Stand-ins:** no screen cone (a far puppet in
//! view is still sent at the far rate); corpses and projectiles are not filtered.

use std::collections::{BTreeMap, BTreeSet};

use ss2_core::math::Vec3;
use ss2_sim::EntityId;

use super::{PlayerNet, Writer};
use crate::entities::replica::WorldNet;

/// The knobs of the filter and the budget.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Budget {
    /// The payload size a client's snapshot should stay under, bytes.
    pub cap_bytes: usize,
    /// Within this distance of any player, an entity is always sent when it changed (metres).
    pub always_m: f32,
    /// Within this distance, it is sent every snapshot while the budget allows (metres).
    pub near_m: f32,
    /// A far entity is sent every this many snapshots.
    pub far_every: u32,
    /// No changed entity waits longer than this many snapshots.
    pub max_skip: u32,
    /// An unchanged entity is told again after this many snapshots.
    pub refresh: u32,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            cap_bytes: 6000,
            always_m: 35.0,
            near_m: 80.0,
            far_every: 4,
            max_skip: 8,
            refresh: 32,
        }
    }
}

/// How long a destroyed id stays in the list, snapshots (a client that missed more is resynced).
const DESTROYED_KEEP: u32 = 60;

/// What the host last did for one client, for the diagnostics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BudgetStats {
    /// The size of the last snapshot, bytes.
    pub bytes: usize,
    /// The entities in it.
    pub sent: usize,
    /// The entities left out for the cap.
    pub dropped: usize,
    /// The entities that went over the cap because they had to.
    pub forced: usize,
}

/// The per-client memory of the host, behind [`crate::play::PlaySession`].
#[derive(Debug, Default)]
pub struct CoopViews {
    /// The knobs, for every client.
    pub config: Budget,
    viewers: BTreeMap<u8, ViewerState>,
}

impl CoopViews {
    /// Forget `slot`: its next snapshot is whole.
    pub fn resync(&mut self, slot: u8) {
        self.viewers.remove(&slot);
    }

    /// The numbers of the last snapshot made for `slot`.
    #[must_use]
    pub fn stats(&self, slot: u8) -> Option<BudgetStats> {
        self.viewers.get(&slot).map(|v| v.stats)
    }

    pub(super) fn viewer(&mut self, slot: u8) -> (Budget, &mut ViewerState) {
        (self.config, self.viewers.entry(slot).or_default())
    }
}

#[derive(Debug)]
struct Sent {
    snap: u32,
    /// The snapshot in which the record last differed from the one before.
    changed_at: u32,
    record: Vec<u8>,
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
}

/// What goes into one partial snapshot: indices into the [`WorldNet`] lists, ascending.
#[derive(Debug, Default)]
pub struct Selected {
    pub puppets: Vec<usize>,
    pub items: Vec<usize>,
    pub props: Vec<usize>,
    pub destroyed: Vec<EntityId>,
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
    record: Vec<u8>,
    pos: Vec3,
    cost: usize,
    score: f32,
    changed_at: u32,
}

/// An entity that stopped changing is told again every this many snapshots...
const REPEAT_EVERY: u32 = 3;
/// ... for this many snapshots after its last change.
const REPEAT_FOR: u32 = 13;

/// What an entity that waited past [`Budget::max_skip`] gets on top of its score: it goes before
/// every other candidate, but the cap still holds (only *always* ones and new ones are forced).
fn overdue(age: u32, cfg: &Budget) -> f32 {
    if age >= cfg.max_skip { 5_000.0 } else { 0.0 }
}

impl ViewerState {
    /// Whether the next snapshot is the first (whole) one.
    pub(super) fn is_new(&self) -> bool {
        !self.started
    }

    /// The first snapshot goes whole: remember all of it.
    pub(super) fn begin(&mut self, net: &WorldNet) {
        self.started = true;
        self.snap = 1;
        self.sent.clear();
        self.roster.clear();
        self.destroyed.clear();
        let now = self.snap;
        for p in &net.puppets {
            let mut w = Writer::default();
            w.puppet(p);
            self.sent.insert(
                p.id,
                Sent {
                    snap: now,
                    changed_at: now,
                    record: w.0,
                    pos: p.position,
                },
            );
            self.roster.insert(p.id);
        }
        for b in net.items.iter().chain(&net.props) {
            let mut w = Writer::default();
            w.body(b);
            self.sent.insert(
                b.id,
                Sent {
                    snap: now,
                    changed_at: now,
                    record: w.0,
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

    /// Starts the next partial snapshot: counts it, and works out what is gone since the last.
    pub(super) fn advance(&mut self, net: &WorldNet) -> Vec<EntityId> {
        self.snap += 1;
        let now = self.snap;
        let current: BTreeSet<EntityId> = net
            .puppets
            .iter()
            .map(|p| p.id)
            .chain(net.items.iter().map(|b| b.id))
            .collect();
        for id in self.roster.difference(&current) {
            self.destroyed.push((*id, now));
            self.sent.remove(id);
        }
        self.roster = current;
        self.destroyed
            .retain(|(_, at)| now.saturating_sub(*at) < DESTROYED_KEEP);
        self.destroyed.iter().map(|(id, _)| *id).collect()
    }

    /// Chooses what goes into this snapshot (after [`Self::advance`]) within the budget
    /// `pool_bytes` (the cap less what the rest of the snapshot takes).
    pub(super) fn select(
        &mut self,
        cfg: &Budget,
        net: &WorldNet,
        players: &[PlayerNet],
        pool_bytes: usize,
        destroyed: Vec<EntityId>,
    ) -> Selected {
        let now = self.snap;
        let mut must: Vec<Cand> = Vec::new();
        let mut may: Vec<Cand> = Vec::new();
        let dist_of = |at: Vec3| {
            players
                .iter()
                .map(|p| (p.feet - at).length())
                .fold(f32::INFINITY, f32::min)
        };
        let mut consider = |kind: u8,
                            idx: usize,
                            id: EntityId,
                            pos: Vec3,
                            record: Vec<u8>,
                            extra: usize,
                            urgent: bool| {
            let dist = if players.is_empty() {
                0.0
            } else {
                dist_of(pos)
            };
            let class = if urgent || dist < cfg.always_m {
                Class::Always
            } else if dist < cfg.near_m {
                Class::Near
            } else {
                Class::Far
            };
            let prev = self.sent.get(&id);
            let age = prev.map_or(u32::MAX, |s| now.saturating_sub(s.snap));
            let changed = prev.is_none_or(|s| s.record != record);
            let moved = prev.map_or(0.0, |s| (s.pos - pos).length());
            let cost = record.len() + extra;
            let urgency = age.min(64) as f32 * 4.0 + moved.min(10.0) * 3.0 - dist * 0.05;
            let changed_at = match prev {
                Some(s) if !changed => s.changed_at,
                _ => now,
            };
            let (is_must, score) = if prev.is_none() {
                (true, 0.0)
            } else if !changed {
                // The last change is told again a few times (the snapshots are not
                // acknowledged here, a lost one would leave the replica wrong for good), then
                // rarely.
                let repeat = now.saturating_sub(changed_at) < REPEAT_FOR && age >= REPEAT_EVERY;
                if repeat {
                    (false, 50.0 + urgency)
                } else if age >= cfg.refresh {
                    (false, 1.0 + urgency)
                } else {
                    return;
                }
            } else {
                match class {
                    Class::Always => (true, 0.0),
                    Class::Near => (false, 20_000.0 + urgency + overdue(age, cfg)),
                    Class::Far => {
                        let turn = (id.to_u64().wrapping_add(u64::from(now)))
                            % u64::from(cfg.far_every.max(1))
                            == 0;
                        if !turn && age < cfg.far_every {
                            return;
                        }
                        (false, 10.0 + urgency + overdue(age, cfg))
                    }
                }
            };
            let cand = Cand {
                kind,
                idx,
                id,
                record,
                pos,
                cost,
                score,
                changed_at,
            };
            if is_must {
                must.push(cand);
            } else {
                may.push(cand);
            }
        };
        for (i, p) in net.puppets.iter().enumerate() {
            let mut w = Writer::default();
            w.puppet(p);
            let blob = rmp_serde::to_vec(&(p.intent, &p.locomotion)).map_or(0, |b| b.len());
            consider(0, i, p.id, p.position, w.0, 4 + blob, p.urgent || !p.alive);
        }
        for (kind, list) in [(1, &net.items), (2, &net.props)] {
            for (i, b) in list.iter().enumerate() {
                let mut w = Writer::default();
                w.body(b);
                consider(kind, i, b.id, b.position, w.0, 0, false);
            }
        }
        let forced = must.len();
        let mut used: usize = must.iter().map(|c| c.cost).sum();
        may.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.id.cmp(&b.id)));
        let mut chosen = must;
        let mut dropped = 0;
        for c in may {
            if used + c.cost <= pool_bytes {
                used += c.cost;
                chosen.push(c);
            } else {
                dropped += 1;
            }
        }
        let mut sel = Selected {
            destroyed,
            ..Selected::default()
        };
        let sent = chosen.len();
        for c in chosen {
            match c.kind {
                0 => sel.puppets.push(c.idx),
                1 => sel.items.push(c.idx),
                _ => sel.props.push(c.idx),
            }
            self.sent.insert(
                c.id,
                Sent {
                    snap: now,
                    changed_at: c.changed_at,
                    record: c.record,
                    pos: c.pos,
                },
            );
        }
        sel.puppets.sort_unstable();
        sel.items.sort_unstable();
        sel.props.sort_unstable();
        self.stats = BudgetStats {
            bytes: 0,
            sent,
            dropped,
            forced: if used > pool_bytes { forced } else { 0 },
        };
        sel
    }

    pub(super) fn note_bytes(&mut self, bytes: usize) {
        self.stats.bytes = bytes;
    }
}
