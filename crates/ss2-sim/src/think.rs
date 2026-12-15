//! The think queue: per-entity calls scheduled for a later tick (roadmap T08-002; spec
//! `docs/re/main-loop.md`, section 7 and the T01-087 mapping onto `ss2-sim`).
//!
//! The rules, from the spec:
//!
//! * An entry is `(entity, due tick, state id)`. **An entity has at most one entry**: scheduling a
//!   new one removes its old one first.
//! * A delay becomes a due tick by `due = now + round(seconds × tick_hz)` ([`due_tick_after`]):
//!   never early, late by up to one tick. A delay that rounds to zero ticks is due at once.
//! * Draining runs **every entry whose due tick is at or before the current tick**, earliest first;
//!   **entries due at the same tick run in the order they were scheduled** (a FIFO on ties: the
//!   original keeps a sorted list and inserts after every entry with an equal or smaller due time).
//!   This is reproduced with a sequence number given at scheduling time and a key of
//!   `(due_tick, sequence)`, so an entry re-armed for the **same** tick while the queue drains goes
//!   **after** the entries already waiting for that tick and still runs in the same drain.
//!
//! Sim-safe: ordered maps only, no clock.

use std::collections::BTreeMap;

use crate::entity::EntityId;

/// A scheduled call: which entity and which state (an identifier the entity's class interprets).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Think {
    /// The entity to call.
    pub entity: EntityId,
    /// The state or function the entity asked for.
    pub state: u32,
    /// The tick it was due at (at or before the tick it runs in).
    pub due_tick: u64,
}

/// The pending calls, ordered by `(due_tick, sequence)`.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ThinkQueue {
    by_key: BTreeMap<(u64, u64), (EntityId, u32)>,
    by_entity: BTreeMap<EntityId, (u64, u64)>,
    next_sequence: u64,
}

/// The tick at which a call `seconds` from tick `now` is due at `tick_hz` ticks per second:
/// `now + round(seconds × tick_hz)`, computed on `f32` and rounded to nearest with ties to even,
/// like the original's conversion of a float to its time unit (`main-loop.md`, section 1). A
/// negative or NaN delay is due at once.
pub fn due_tick_after(now: u64, seconds: f32, tick_hz: u32) -> u64 {
    let ticks = (seconds * tick_hz as f32).round_ties_even();
    if ticks.is_nan() || ticks <= 0.0 {
        return now;
    }
    // `as` saturates for huge values.
    now.saturating_add(ticks as u64)
}

impl ThinkQueue {
    /// An empty queue.
    pub fn new() -> Self {
        Self::default()
    }

    /// Schedule `entity` to think `state` at `due_tick`, replacing its pending entry if it has one.
    pub fn set(&mut self, entity: EntityId, due_tick: u64, state: u32) {
        self.clear(entity);
        let key = (due_tick, self.next_sequence);
        self.next_sequence += 1;
        self.by_key.insert(key, (entity, state));
        self.by_entity.insert(entity, key);
    }

    /// Remove the pending entry of `entity`; returns whether there was one.
    pub fn clear(&mut self, entity: EntityId) -> bool {
        match self.by_entity.remove(&entity) {
            Some(key) => {
                self.by_key.remove(&key);
                true
            }
            None => false,
        }
    }

    /// The pending entry of `entity`: its due tick and state.
    pub fn pending(&self, entity: EntityId) -> Option<(u64, u32)> {
        let key = self.by_entity.get(&entity)?;
        self.by_key.get(key).map(|&(_, state)| (key.0, state))
    }

    /// Take the next entry due at or before `now`, if any (call it in a loop to drain: entries
    /// added meanwhile for a tick at or before `now` are returned by the same loop).
    pub fn pop_due(&mut self, now: u64) -> Option<Think> {
        let (&key, _) = self.by_key.first_key_value()?;
        if key.0 > now {
            return None;
        }
        let (entity, state) = self.by_key.remove(&key)?;
        self.by_entity.remove(&entity);
        Some(Think {
            entity,
            state,
            due_tick: key.0,
        })
    }

    /// How many entries are pending.
    pub fn len(&self) -> usize {
        self.by_key.len()
    }

    /// Whether none is.
    pub fn is_empty(&self) -> bool {
        self.by_key.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(i: u32) -> EntityId {
        EntityId::new(i, 0)
    }

    #[test]
    fn the_spec_vector_of_a_half_second_at_60_hz() {
        // main-loop.md vector 24.
        assert_eq!(due_tick_after(600, 0.5, 60), 630);
        // Half a tick rounds to even: due at once, fired in the same drain (vector 24).
        assert_eq!(due_tick_after(600, 1.0 / 120.0, 60), 600);
        assert_eq!(due_tick_after(600, 1.5 / 60.0, 60), 602); // 1.5 ticks: to even
        assert_eq!(due_tick_after(600, 1.0 / 60.0, 60), 601);
        assert_eq!(due_tick_after(600, -3.0, 60), 600);
        assert_eq!(due_tick_after(600, f32::NAN, 60), 600);
        assert_eq!(due_tick_after(u64::MAX - 1, 1e30, 60), u64::MAX);
    }

    #[test]
    fn ties_run_in_scheduling_order_and_earlier_ticks_first() {
        let mut q = ThinkQueue::new();
        q.set(e(5), 10, 1);
        q.set(e(1), 10, 2);
        q.set(e(3), 9, 3);
        q.set(e(2), 11, 4);
        let mut got = Vec::new();
        while let Some(t) = q.pop_due(10) {
            got.push((t.entity.index(), t.due_tick));
        }
        assert_eq!(got, vec![(3, 9), (5, 10), (1, 10)]);
        assert_eq!(q.len(), 1);
        assert_eq!(q.pending(e(2)), Some((11, 4)));
    }

    #[test]
    fn a_same_tick_re_arm_is_appended_after_what_is_already_due() {
        let mut q = ThinkQueue::new();
        q.set(e(1), 5, 0);
        q.set(e(2), 5, 0);
        q.set(e(3), 5, 0);
        let mut order = Vec::new();
        let mut rearmed = false;
        while let Some(t) = q.pop_due(5) {
            order.push(t.entity.index());
            if t.entity == e(1) && !rearmed {
                // Entity 1 re-arms itself for this same tick, and also schedules entity 4.
                q.set(e(1), 5, 7);
                q.set(e(4), 4, 0);
                rearmed = true;
            }
        }
        // 4 is due earlier than the waiting batch, so it goes first; 1's re-arm goes after 2 and 3.
        assert_eq!(order, vec![1, 4, 2, 3, 1]);
        assert!(q.is_empty());
    }

    #[test]
    fn one_entry_per_entity_and_clearing() {
        let mut q = ThinkQueue::new();
        q.set(e(1), 5, 1);
        q.set(e(2), 5, 2);
        q.set(e(1), 3, 9); // replaces, and goes by its new key
        assert_eq!(q.len(), 2);
        assert_eq!(q.pending(e(1)), Some((3, 9)));
        assert!(q.clear(e(2)));
        assert!(!q.clear(e(2)));
        assert_eq!(q.pop_due(2), None, "never early");
        assert_eq!(q.pop_due(3).map(|t| t.state), Some(9));
        assert!(q.is_empty());
        assert_eq!(q.pending(e(1)), None);
    }

    #[test]
    fn a_replaced_entry_takes_a_new_place_in_the_tie_order() {
        let mut q = ThinkQueue::new();
        q.set(e(1), 5, 0);
        q.set(e(2), 5, 0);
        q.set(e(1), 5, 0); // re-scheduled: now after 2
        let order: Vec<u32> = std::iter::from_fn(|| q.pop_due(5))
            .map(|t| t.entity.index())
            .collect();
        assert_eq!(order, vec![2, 1]);
    }
}
