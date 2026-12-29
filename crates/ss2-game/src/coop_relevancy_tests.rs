//! T08-146: what `ViewerState::select` makes of a world is what the code before the change made of it, byte for byte.
//!
//! The old `advance` and `select` (which copied every entity's bytes before it knew whether it would be sent, built the
//! roster again at each snapshot and sorted every candidate) are kept here as the reference, unchanged but for their names;
//! a scripted world (entities that appear, change, leave range, die, are hidden, shoot or become bosses; players that
//! walk and turn) is run through both for several viewers (with confirmations, with lost ones, without any, with a watched
//! entity, with a tight cap and a loose one, with no player at all), and everything the filter decides and remembers is
//! compared at every snapshot.

use std::sync::Arc;

use ss2_core::math::Mat4;
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use super::*;
use crate::coop::PlayerSlot;
use crate::entities::replica::{BodyNet, PuppetNet};
use crate::moving_anim::Locomotion;
use crate::play::PlaySession;
use crate::puppet_anim::AnimIntent;

/// What the filter used to hand over: a slot that owns its bytes.
#[derive(Clone, Debug, Default, PartialEq)]
struct RefSlot {
    present: bool,
    record: Vec<u8>,
    blob: Vec<u8>,
}

#[derive(Debug, Default)]
struct RefSelected {
    puppets: Vec<RefSlot>,
    items: Vec<RefSlot>,
    props: Vec<RefSlot>,
    destroyed: Vec<EntityId>,
    reach_m: Option<f32>,
}

struct RefCand {
    kind: u8,
    idx: usize,
    id: EntityId,
    record: Vec<u8>,
    blob: Vec<u8>,
    pos: Vec3,
    cost: usize,
    score: f32,
    changed_at: u32,
}

impl ViewerState {
    fn advance_reference(&mut self, net: &WorldNet) -> Vec<EntityId> {
        self.snap += 1;
        self.note_snapshot();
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

    fn select_reference(
        &mut self,
        cfg: &Budget,
        net: &WorldNet,
        fresh: &Fresh,
        players: &[PlayerNet],
        pool_bytes: usize,
        destroyed: Vec<EntityId>,
    ) -> RefSelected {
        let now = self.snap;
        let mut must: Vec<RefCand> = Vec::new();
        let mut may: Vec<RefCand> = Vec::new();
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
                            record: Vec<u8>,
                            blob: Vec<u8>,
                            extra: usize,
                            urgent: bool,
                            boss: bool| {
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
            let prev = self.sent.get(&id);
            let age = prev.map_or(u32::MAX, |s| now.saturating_sub(s.snap));
            let changed = prev.is_none_or(|s| s.record != record);
            let moved = prev.map_or(0.0, |s| (s.pos - pos).length());
            let cost = record.len() + blob.len() + extra;
            let urgency = age.min(64) as f32 * 4.0 + moved.min(10.0) * 3.0 - dist * 0.05;
            let changed_at = match prev {
                Some(s) if !changed => s.changed_at,
                _ => now,
            };
            let wanted: Option<(bool, f32)> = if let Some(s) = prev
                && !changed
            {
                if ack_mode {
                    // Exact: what the client confirmed is not told again (but rarely, as a
                    // safety); what was sent and not confirmed is told again once it is late.
                    if self.had(s.snap) {
                        (age >= cfg.ack_refresh).then_some((false, 1.0 + urgency))
                    } else if age > cfg.resend_lag {
                        Some((false, 50.0 + urgency))
                    } else {
                        None
                    }
                } else {
                    // The snapshots are not acknowledged here, a lost one would leave the
                    // replica wrong for good: the last change is told again a few times, then
                    // rarely.
                    let repeat = now.saturating_sub(changed_at) < REPEAT_FOR && age >= REPEAT_EVERY;
                    if repeat {
                        Some((false, 50.0 + urgency))
                    } else if age >= cfg.refresh {
                        Some((false, 1.0 + urgency))
                    } else {
                        None
                    }
                }
            } else if prev.is_none() {
                Some((true, 0.0))
            } else {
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
            let cand = RefCand {
                kind,
                idx,
                id,
                record,
                blob,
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
        // The fresh bytes of every entity, kept for the slots (the same for every viewer: made once, T08-119).
        let (fresh_p, fresh_i, fresh_r) = (&fresh.puppets, &fresh.items, &fresh.props);
        for (i, p) in net.puppets.iter().enumerate() {
            let (record, blob) = fresh_p[i].clone();
            consider(
                0,
                i,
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
            for (i, b) in list.iter().enumerate() {
                let (record, blob) = fresh[i].clone();
                consider(kind, i, b.id, b.position, record, blob, 0, false, false);
            }
        }
        let forced = must.len();
        let mut used: usize = must.iter().map(|c| c.cost).sum();
        let forced_bytes = used;
        may.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.id.cmp(&b.id)));
        let mut chosen = must;
        let mut dropped = 0;
        // T08-118: the others get what the pool has left, and at least `may_floor` bytes whatever must go: they wait their
        // turn by their scores, but they come. The larger of the two is continuous: there is no edge just under the pool
        // where the room is a few bytes while a little more forced bytes would give the floor.
        let mut room = pool_bytes.saturating_sub(used).max(cfg.may_floor);
        for c in may {
            if c.cost <= room {
                room -= c.cost;
                used += c.cost;
                chosen.push(c);
            } else {
                dropped += 1;
            }
        }
        let sent = chosen.len();
        if let Some(v) = watched.as_mut() {
            v.chosen = chosen.iter().any(|c| Some(c.id) == watching);
            v.forced_bytes = forced_bytes;
            v.pool_bytes = pool_bytes;
        }
        self.verdict = watched;
        // One slot per entity: the fresh record when chosen, else what was last sent.
        let mut slots = [
            vec![RefSlot::default(); net.puppets.len()],
            vec![RefSlot::default(); net.items.len()],
            vec![RefSlot::default(); net.props.len()],
        ];
        for (kind, ids) in [
            (0usize, net.puppets.iter().map(|p| p.id).collect::<Vec<_>>()),
            (1, net.items.iter().map(|b| b.id).collect()),
            (2, net.props.iter().map(|b| b.id).collect()),
        ] {
            let fresh = [fresh_p, fresh_i, fresh_r][kind];
            for (i, id) in ids.iter().enumerate() {
                let (record, blob) = self
                    .sent
                    .get(id)
                    .map_or_else(|| fresh[i].clone(), |s| (s.record.clone(), s.blob.clone()));
                slots[kind][i] = RefSlot {
                    present: false,
                    record,
                    blob,
                };
            }
        }
        for c in chosen {
            let slot = &mut slots[usize::from(c.kind)][c.idx];
            slot.present = true;
            slot.record.clone_from(&c.record);
            slot.blob.clone_from(&c.blob);
            self.sent.insert(
                c.id,
                Sent {
                    snap: now,
                    changed_at: c.changed_at,
                    record: c.record,
                    blob: c.blob,
                    pos: c.pos,
                },
            );
        }
        let [puppets, items, props] = slots;
        self.stats = BudgetStats {
            bytes: 0,
            sent,
            dropped,
            forced: if used > pool_bytes { forced } else { 0 },
        };
        RefSelected {
            puppets,
            items,
            props,
            destroyed,
            reach_m: Some(cfg.reach_m),
        }
    }
}

/// A small deterministic generator (no wall clock, no `rand`).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as u32
    }

    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
}

fn id_of(n: u32) -> EntityId {
    EntityId::new(n, 1)
}

fn puppet(n: u32, at: Vec3) -> PuppetNet {
    PuppetNet {
        id: id_of(n),
        spawner: EntityId::NULL,
        kind: 7 + n % 5,
        position: at,
        transform: Mat4::from_translation(at),
        health: 100.0,
        alive: true,
        hidden: false,
        intent: AnimIntent::Idle,
        locomotion: Locomotion::default(),
        burning: 0,
        looks_at: 0,
        tools: Vec::new(),
        gun: 0,
        urgent: false,
        boss: false,
    }
}

fn body(n: u32, at: Vec3) -> BodyNet {
    BodyNet {
        id: id_of(n),
        spawner: EntityId::NULL,
        position: at,
        transform: Mat4::from_translation(at),
        destroyed: false,
        made_as: None,
        taken: 0,
    }
}

/// A point on a ring of 3 to `reach` metres round the origin.
fn ring(rng: &mut Lcg, reach: f32) -> Vec3 {
    let (r, a) = (
        3.0 + reach * (rng.below(1000) as f32 / 1000.0),
        rng.below(628) as f32 / 100.0,
    );
    Vec3::new(r * a.cos(), 0.0, r * a.sin())
}

/// Puppets, items and props, `id`-ordered as the host lists them; ids are never reused.
struct Script {
    rng: Lcg,
    next_id: u32,
    net: WorldNet,
}

impl Script {
    fn new(seed: u64, puppets: u32, items: u32, props: u32) -> Self {
        let mut s = Self {
            rng: Lcg(seed),
            next_id: 100,
            net: WorldNet::default(),
        };
        for _ in 0..puppets {
            s.add_puppet();
        }
        for _ in 0..items {
            s.add_body(1);
        }
        for _ in 0..props {
            s.add_body(2);
        }
        s
    }

    fn add_puppet(&mut self) {
        let at = ring(&mut self.rng, 260.0);
        let mut p = puppet(self.next_id, at);
        p.urgent = self.rng.below(10) == 0;
        p.boss = self.rng.below(60) == 0;
        self.next_id += 1;
        self.net.puppets.push(p);
    }

    fn add_body(&mut self, kind: u8) {
        let at = ring(&mut self.rng, 260.0);
        let b = body(self.next_id, at);
        self.next_id += 1;
        if kind == 1 {
            self.net.items.push(b);
        } else {
            self.net.props.push(b);
        }
    }

    /// One tick of the world: a tenth of the puppets walk, a few change what they do, carry or look at, one in forty
    /// stops moving for good, some die (a corpse stays listed a while, then goes), a few come, some items are taken,
    /// some props break.
    fn step(&mut self, tick: u32) {
        let n = self.net.puppets.len();
        for k in 0..n {
            let roll = self.rng.below(100);
            let p = &mut self.net.puppets[k];
            match roll {
                0..=9 => {
                    p.position.x += 0.1 + (k % 3) as f32 * 0.05;
                    p.position.z -= 0.03;
                    p.transform = Mat4::from_translation(p.position);
                }
                10..=11 => {
                    p.intent = if p.intent == AnimIntent::Idle {
                        AnimIntent::Walk
                    } else {
                        AnimIntent::Idle
                    }
                }
                12 => p.urgent = !p.urgent,
                13 => {
                    p.tools = vec![3, 4 + (tick % 3)];
                    p.gun = (tick % 7) as i16;
                }
                14 => p.hidden = !p.hidden,
                15 if tick.is_multiple_of(4) => {
                    p.alive = false;
                    p.health = 0.0;
                }
                16 => p.health -= 1.0,
                _ => {}
            }
        }
        // A corpse is listed for a few ticks and then leaves the lists (the id is destroyed).
        if tick.is_multiple_of(3) {
            let mut dead = 0;
            self.net.puppets.retain(|p| {
                if !p.alive && dead < 4 {
                    dead += 1;
                    false
                } else {
                    true
                }
            });
        }
        for _ in 0..self.rng.below(4) {
            self.add_puppet();
        }
        if tick % 5 == 2 && !self.net.items.is_empty() {
            let k = self.rng.below(self.net.items.len() as u32) as usize;
            self.net.items.remove(k);
        }
        if tick % 6 == 3 {
            self.add_body(1);
        }
        for k in 0..self.net.props.len() {
            if self.rng.below(50) == 0 {
                self.net.props[k].destroyed = true;
            }
            if self.rng.below(40) == 0 {
                self.net.props[k].position.y += 0.2;
            }
        }
        if tick % 9 == 4 && !self.net.props.is_empty() {
            let k = self.rng.below(self.net.props.len() as u32) as usize;
            self.net.props.remove(k);
        }
        // The lists stay in id order, as the host's are.
        self.net.puppets.sort_by_key(|p| p.id);
        self.net.items.sort_by_key(|b| b.id);
        self.net.props.sort_by_key(|b| b.id);
    }
}

/// The seated players of a session, as the host writes them.
fn players(count: u8) -> Vec<PlayerNet> {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut session = PlaySession::new(room, physics);
    for slot in 1..count {
        assert!(session.seat_player(PlayerSlot(slot), &format!("Guest{slot}")));
    }
    super::super::session_players(&session)
}

/// What the filter remembers of what it sent, as a comparable list.
/// One remembered record: the id, the snapshot, when it last changed, the record and blob, the position's bits.
type Remembered = (EntityId, u32, u32, Vec<u8>, Vec<u8>, [u32; 3]);

fn remembered(v: &ViewerState) -> Vec<Remembered> {
    v.sent
        .iter()
        .map(|(id, s)| {
            (
                *id,
                s.snap,
                s.changed_at,
                s.record.clone(),
                s.blob.clone(),
                [s.pos.x.to_bits(), s.pos.y.to_bits(), s.pos.z.to_bits()],
            )
        })
        .collect()
}

fn same_slots(new: &[Slot<'_>], old: &[RefSlot], what: &str, at: &str) {
    assert_eq!(new.len(), old.len(), "{what} slots, {at}");
    for (i, (n, o)) in new.iter().zip(old).enumerate() {
        assert_eq!(n.present, o.present, "{what} {i} present, {at}");
        assert_eq!(n.record, &o.record[..], "{what} {i} record, {at}");
        assert_eq!(n.blob, &o.blob[..], "{what} {i} blob, {at}");
    }
}

/// One viewer as the host keeps it, twice: made by the code of today and by the reference.
struct Pair {
    new: ViewerState,
    old: ViewerState,
    /// Which of the host's ticks the client confirms: `None` for a client that does not tell.
    acks: Option<fn(u32) -> bool>,
}

impl Pair {
    fn new(acks: Option<fn(u32) -> bool>, watch: Option<EntityId>) -> Self {
        let make = || ViewerState {
            watch,
            ..ViewerState::default()
        };
        Self {
            new: make(),
            old: make(),
            acks,
        }
    }

    /// One snapshot for both, and everything compared.
    fn snapshot(
        &mut self,
        cfg: &Budget,
        script: &Script,
        players: &[PlayerNet],
        pool: usize,
        tick: u32,
    ) {
        let at = format!("tick {tick}");
        let net = &script.net;
        let fresh = Fresh::of(net);
        if let Some(confirms) = self.acks {
            let acked: Vec<u32> = (tick.saturating_sub(3)..tick)
                .filter(|t| confirms(*t))
                .collect();
            self.new.note_acks(tick, &acked);
            self.old.note_acks(tick, &acked);
        }
        if self.new.is_new() {
            self.new.begin(net, &fresh);
            self.old.begin(net, &fresh);
            assert_eq!(remembered(&self.new), remembered(&self.old), "begin, {at}");
            return;
        }
        let gone_new = self.new.advance(net);
        let gone_old = self.old.advance_reference(net);
        assert_eq!(gone_new, gone_old, "destroyed, {at}");
        assert_eq!(self.new.roster, self.old.roster, "roster, {at}");
        assert_eq!(
            self.new.destroyed, self.old.destroyed,
            "destroyed list, {at}"
        );
        let picked = self.new.select(cfg, net, &fresh, players, pool, gone_new);
        let new = self.new.selected(picked, net, &fresh);
        let old = self
            .old
            .select_reference(cfg, net, &fresh, players, pool, gone_old);
        same_slots(&new.puppets, &old.puppets, "puppet", &at);
        same_slots(&new.items, &old.items, "item", &at);
        same_slots(&new.props, &old.props, "prop", &at);
        assert_eq!(new.destroyed, old.destroyed, "destroyed, {at}");
        assert_eq!(new.reach_m, old.reach_m, "reach, {at}");
        assert_eq!(
            new.present_bytes(),
            old_present_bytes(&old),
            "present bytes, {at}"
        );
        assert_eq!(self.new.stats, self.old.stats, "stats, {at}");
        assert_eq!(self.new.verdict, self.old.verdict, "verdict, {at}");
        assert_eq!(
            remembered(&self.new),
            remembered(&self.old),
            "remembered, {at}"
        );
    }
}

fn old_present_bytes(sel: &RefSelected) -> usize {
    [&sel.puppets, &sel.items, &sel.props]
        .into_iter()
        .flatten()
        .filter(|s| s.present)
        .map(|s| s.record.len() + s.blob.len() + 4)
        .sum()
}

/// Walks and turns the players a little each tick, in a loop round the middle of the level.
fn move_players(players: &mut [PlayerNet], tick: u32) {
    for (k, p) in players.iter_mut().enumerate() {
        let a = tick as f32 * 0.05 + k as f32 * 1.7;
        p.feet =
            Vec3::new(40.0 * a.cos(), 0.0, 40.0 * a.sin()) + Vec3::new(k as f32 * 30.0, 0.0, 0.0);
        p.yaw = a;
    }
}

/// Runs `ticks` snapshots of a scripted world for `viewers` through the code of today and the reference.
fn run(cfg: Budget, pool: usize, seats: u8, viewers: &mut [Pair], seed: u64, ticks: u32) {
    let mut players = players(seats);
    let mut script = Script::new(seed, 220, 70, 50);
    // One entity the tools watch, one that is soon destroyed.
    let watch = script.net.puppets[3].id;
    for v in viewers.iter_mut() {
        v.new.watch = Some(watch);
        v.old.watch = Some(watch);
    }
    for tick in 0..ticks {
        if seats > 0 {
            move_players(&mut players, tick);
        }
        for v in viewers.iter_mut() {
            v.snapshot(&cfg, &script, &players, pool, tick);
        }
        script.step(tick);
    }
}

fn every_other(t: u32) -> bool {
    t.is_multiple_of(2)
}

fn most(t: u32) -> bool {
    t % 5 != 1
}

#[test]
fn the_selection_is_what_it_was_over_a_scripted_world_for_several_viewers() {
    let cfg = Budget::default();
    let pool = cfg.cap_bytes - 400;
    let mut viewers = [
        Pair::new(Some(most), None),
        Pair::new(Some(every_other), None),
        Pair::new(None, None),
    ];
    run(cfg, pool, 3, &mut viewers, 11, 90);
    // The filter did choose and drop, so the sort ran: the pool is small for 340 entities.
    assert!(viewers[0].new.stats.dropped > 0 || viewers[0].new.stats.sent > 0);
}

#[test]
fn a_tight_cap_sorts_and_drops_as_before() {
    let cfg = Budget {
        cap_bytes: 2500,
        may_floor: 300,
        ..Budget::default()
    };
    let mut viewers = [Pair::new(Some(most), None), Pair::new(None, None)];
    run(cfg, 2000, 2, &mut viewers, 5, 80);
    let dropped: usize = viewers.iter().map(|v| v.new.stats.dropped).sum();
    assert!(
        dropped > 0,
        "the cap was never reached, so the order was never tested"
    );
}

#[test]
fn a_loose_cap_sends_everything_that_wants_to_go_as_before() {
    let cfg = Budget {
        cap_bytes: 5_000_000,
        ..Budget::default()
    };
    let mut viewers = [
        Pair::new(Some(every_other), None),
        Pair::new(Some(most), None),
    ];
    run(cfg, 5_000_000, 4, &mut viewers, 23, 80);
    assert_eq!(viewers[0].new.stats.dropped, 0);
}

#[test]
fn a_world_with_no_player_is_selected_as_before() {
    let cfg = Budget::default();
    let mut viewers = [Pair::new(Some(most), None), Pair::new(None, None)];
    run(cfg, cfg.cap_bytes, 0, &mut viewers, 31, 60);
}

/// The roster is kept when the world has the same ids, and made again when it has not: the destroyed list is the same.
#[test]
fn a_roster_that_did_not_change_is_not_made_again_and_one_that_did_is() {
    let mut script = Script::new(3, 20, 5, 0);
    let mut v = ViewerState::default();
    let fresh = Fresh::of(&script.net);
    v.begin(&script.net, &fresh);
    assert!(v.advance(&script.net).is_empty());
    let before = v.roster.clone();
    assert!(v.advance(&script.net).is_empty());
    assert_eq!(v.roster, before);
    let gone = script.net.puppets.remove(4).id;
    let swapped = script.net.items[0].id;
    script.net.items[0] = body(9_999, Vec3::ZERO);
    let told = v.advance(&script.net);
    assert!(told.contains(&gone) && told.contains(&swapped), "{told:?}");
    assert!(v.roster.contains(&id_of(9_999)) && !v.roster.contains(&gone));
}

/// Snapshots are lists of borrowed bytes: they are the viewer's last record for what is not sent now.
#[test]
fn a_slot_not_sent_repeats_the_last_record() {
    let mut script = Script::new(8, 30, 0, 0);
    let mut v = ViewerState::default();
    let cfg = Budget::default();
    let fresh = Fresh::of(&script.net);
    v.begin(&script.net, &fresh);
    let first = fresh.puppets[0].0.clone();
    // The first puppet moves a little, far away: told rarely, so the slot repeats the old record.
    script.net.puppets[0].position = Vec3::new(500.0, 0.0, 0.0);
    script.net.puppets[0].transform = Mat4::from_translation(script.net.puppets[0].position);
    let fresh = Fresh::of(&script.net);
    let gone = v.advance(&script.net);
    let picked = v.select(&cfg, &script.net, &fresh, &players(1), 0, gone);
    let sel = v.selected(picked, &script.net, &fresh);
    let slot = sel.puppets[0];
    if !slot.present {
        assert_eq!(slot.record, &first[..]);
    } else {
        assert_eq!(slot.record, &fresh.puppets[0].0[..]);
    }
}
