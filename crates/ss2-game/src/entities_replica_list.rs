//! T08-169: a replica compares what it holds with the host's list. Every snapshot of the host, a partial one too, has a slot
//! for each puppet, item and prop he has, in which he repeats what he last said of those that have not changed. So a replica
//! can see by itself that somebody is missing here, or is here and gone there, whatever made them differ (a lost snapshot, a
//! fault of either side), and need not wait until the host has something new to say of him. Who appears in a snapshot that is
//! lost is here with the next one, and not when the host has found out that it was lost (0.2 s and a round trip later).

use std::collections::{BTreeMap, BTreeSet};

use ss2_sim::EntityId;

use super::GameplayWorld;

/// So many snapshots in a row (about 0.2 s) what the host does not name is let stand, and who is missing is tried to make.
const SURE: u32 = 6;
/// Who could not be made is tried again after so many snapshots (about a second).
const AGAIN: u32 = 30;

/// What differs from the host's list, and in how many snapshots in a row it did.
#[derive(Debug, Default)]
pub(crate) struct Astray {
    /// Named by the host and not here, by his id.
    missing: BTreeMap<EntityId, u32>,
    /// Here and not named, by the id here.
    left: BTreeMap<EntityId, u32>,
}

impl Astray {
    /// Whether the missing one the host calls `id` is to be made of his repeated record now.
    fn is_due(&self, id: EntityId) -> bool {
        self.missing
            .get(&id)
            .is_none_or(|n| *n < SURE || n.is_multiple_of(AGAIN))
    }
}

fn count(kept: &mut BTreeMap<EntityId, u32>, now: impl Iterator<Item = EntityId>) {
    let next = now
        .map(|id| (id, kept.get(&id).map_or(1, |n| n.saturating_add(1))))
        .collect();
    *kept = next;
}

impl GameplayWorld {
    /// The puppet, item or prop here that stands for the host's `host`.
    fn replica_held(&self, host: EntityId) -> Option<EntityId> {
        self.replica_resolve(host.to_u64()).filter(|id| {
            self.puppets.contains_key(id)
                || self.items.contains_key(id)
                || self.props.contains_key(id)
        })
    }

    /// Whether the host's `host` is missing here and to be made now of the record he repeats of it.
    pub(crate) fn replica_lacks(&self, host: EntityId, astray: &Astray) -> bool {
        self.replica_held(host).is_none() && astray.is_due(host)
    }

    /// Compares this world with the host's list. Returns the ids here of what the host has not had for a while.
    pub(crate) fn replica_compare(
        &self,
        listed: &[EntityId],
        astray: &mut Astray,
    ) -> Vec<EntityId> {
        let mut here = BTreeSet::new();
        let mut missing = Vec::new();
        for &host in listed {
            match self.replica_held(host) {
                Some(local) => {
                    here.insert(local);
                }
                None => missing.push(host),
            }
        }
        count(&mut astray.missing, missing.into_iter());
        // (A prop that is gone is told of by the scenery; the host never says that one is no more.)
        let ours = self.puppets.keys().chain(self.items.keys());
        count(
            &mut astray.left,
            ours.filter(|id| !here.contains(id)).copied(),
        );
        for (id, n) in &astray.missing {
            if *n == SURE {
                tracing::warn!(
                    host = id.to_u64(),
                    "T08-169: the host has somebody or something that cannot be made here"
                );
            }
        }
        let gone: Vec<EntityId> = astray
            .left
            .iter()
            .filter(|(_, n)| **n >= SURE)
            .map(|(id, _)| *id)
            .collect();
        if !gone.is_empty() {
            tracing::warn!(
                ?gone,
                "T08-169: here is what the host does not have any more; it goes"
            );
        }
        gone
    }

    /// Takes away the puppets and items `gone` (ids of this world), as the host's word that they are no more does.
    pub(crate) fn replica_take_away(&mut self, gone: &[EntityId]) {
        let (puppets, items): (Vec<EntityId>, Vec<EntityId>) =
            gone.iter().partition(|id| self.puppets.contains_key(id));
        self.replica_drop_puppets(&puppets);
        self.replica_drop_items(&items);
    }
}
