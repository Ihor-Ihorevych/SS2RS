//! The level's path markers (roadmap T09-046): the chains a patrolling puppet follows.
//!
//! Specs: `docs/re/behavior-marker-movers.md` section 1 (the marker's position, the single path,
//! the path length), `wld-navigation.md` (the marker graph in the data), `brain-movement.md` 5.4
//! (the closest marker). A marker (`SPathMarkerEntity`) has at most one **next** link (`.2`) and one
//! **back** link (`.4`); the chain it lies on has no branch (516 markers are the next of two or
//! more: paths merge, and walking back from a merge follows the one back link).
//!
//! The position a mover uses is the marker's **editor primitive**: the record's placement moved
//! 0.25 m along the marker's own up axis. The record's placement is relative to the marker's parent
//! when it has one (51 markers in 6 retail worlds, exactly those whose saved primitive is not at
//! their record's position; their parents are placed in the world). **Stand-in:** a parent that
//! moves in play does not take its markers along.

use std::collections::BTreeMap;

use ss2_core::math::{Quat, Vec3};
use ss2_sim::EntityId;

/// How far the marker's primitive stands above its record position, along the marker's up axis.
pub const PRIMITIVE_LIFT: f32 = 0.25;

/// `GetPathLength` walks at most this many segments.
const MAX_PATH_STEPS: usize = 1001;

/// One path marker.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PathMarker {
    /// Where a mover sends a puppet: the primitive's position ([`PRIMITIVE_LIFT`]).
    pub position: Vec3,
    /// The marker's own orientation: what a puppet turns to on the last marker of a patrol.
    pub rotation: Quat,
    /// The next marker (`SPathMarkerEntity.2`).
    pub next: Option<EntityId>,
    /// The back marker (`SPathMarkerEntity.4`).
    pub back: Option<EntityId>,
    /// The entity's own number (`CEntity.1`), what a puppet's `en_ulAutoPatrolMarkerEntityID`
    /// names.
    pub number: u32,
}

/// Every path marker of a level, by entity.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Markers {
    markers: BTreeMap<EntityId, PathMarker>,
}

impl Markers {
    /// An empty set.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Add (or replace) marker `id`.
    pub fn insert(&mut self, id: EntityId, marker: PathMarker) {
        self.markers.insert(id, marker);
    }

    /// How many markers there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.markers.len()
    }

    /// Whether there is no marker.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.markers.is_empty()
    }

    /// Marker `id`, if it is one.
    #[must_use]
    pub fn get(&self, id: EntityId) -> Option<&PathMarker> {
        self.markers.get(&id)
    }

    /// Move marker `id` (a script's `macSetPlacement`); nothing when it is not a marker.
    pub fn set_position(&mut self, id: EntityId, position: Vec3) {
        if let Some(marker) = self.markers.get_mut(&id) {
            marker.position = position;
        }
    }

    /// Whether `id` is a path marker.
    #[must_use]
    pub fn contains(&self, id: EntityId) -> bool {
        self.markers.contains_key(&id)
    }

    /// Every marker, in entity order.
    pub fn iter(&self) -> impl Iterator<Item = (EntityId, &PathMarker)> {
        self.markers.iter().map(|(id, m)| (*id, m))
    }

    /// The marker's position (`None` for an entity that is not a marker).
    #[must_use]
    pub fn position(&self, id: EntityId) -> Option<Vec3> {
        self.get(id).map(|m| m.position)
    }

    /// The next marker of `id`.
    #[must_use]
    pub fn next_of(&self, id: EntityId) -> Option<EntityId> {
        self.get(id).and_then(|m| m.next)
    }

    /// The back marker of `id`.
    #[must_use]
    pub fn back_of(&self, id: EntityId) -> Option<EntityId> {
        self.get(id).and_then(|m| m.back)
    }

    /// The marker whose own number is `number` (`en_ulAutoPatrolMarkerEntityID`).
    #[must_use]
    pub fn by_number(&self, number: u32) -> Option<EntityId> {
        self.markers
            .iter()
            .find(|(_, m)| m.number == number)
            .map(|(id, _)| *id)
    }

    /// `GetSinglePath`: the marker itself, its next markers in order, then its back chain, each
    /// walk stopping at an empty link or a marker already in the list (so a loop is safe).
    #[must_use]
    pub fn single_path(&self, start: EntityId) -> Vec<EntityId> {
        let mut path = Vec::new();
        if !self.contains(start) {
            return path;
        }
        let mut at = Some(start);
        while let Some(m) = at {
            if path.contains(&m) {
                break;
            }
            path.push(m);
            at = self.next_of(m);
        }
        let mut at = self.back_of(start);
        while let Some(m) = at {
            if path.contains(&m) {
                break;
            }
            path.push(m);
            at = self.back_of(m);
        }
        path
    }

    /// `GetClosestMarker`: the marker nearest `point` by 3-D distance, no limit; the first of equal
    /// distances wins (entity order).
    #[must_use]
    pub fn closest(&self, point: Vec3) -> Option<EntityId> {
        self.closest_of(point, self.markers.keys().copied())
    }

    /// `GetPathMarkerClosestToPoint` over `candidates`: the strictly nearest, ties keep the first.
    #[must_use]
    pub fn closest_of(
        &self,
        point: Vec3,
        candidates: impl IntoIterator<Item = EntityId>,
    ) -> Option<EntityId> {
        let mut best: Option<(EntityId, f32)> = None;
        for id in candidates {
            let Some(position) = self.position(id) else {
                continue;
            };
            let d = position.distance(point);
            if best.is_none_or(|(_, b)| d < b) {
                best = Some((id, d));
            }
        }
        best.map(|(id, _)| id)
    }

    /// `GetPathLength(a, b, forward)`: the summed 3-D length of the straight segments from `a` to
    /// `b` along next (`forward`) or back links **minus 1.0**; `0.0` when `a` is `b`; `-1.0` when
    /// there is no way (no neighbour, back at `a`, more than 1001 steps). A distinct pair under a
    /// metre apart therefore reads negative, which is the original's own quirk.
    #[must_use]
    pub fn path_length(&self, a: EntityId, b: EntityId, forward: bool) -> f32 {
        if a == b {
            return 0.0;
        }
        let mut sum = -1.0_f32;
        let mut at = a;
        for _ in 0..MAX_PATH_STEPS {
            let neighbour = if forward {
                self.next_of(at)
            } else {
                self.back_of(at)
            };
            let Some(n) = neighbour else {
                return -1.0;
            };
            let (Some(from), Some(to)) = (self.position(at), self.position(n)) else {
                return -1.0;
            };
            sum += from.distance(to);
            if n == a {
                return -1.0;
            }
            if n == b {
                return sum;
            }
            at = n;
        }
        -1.0
    }
}

#[cfg(test)]
#[path = "markers_tests.rs"]
pub(crate) mod tests;
