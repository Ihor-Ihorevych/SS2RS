//! The doors and movers of a co-op replica between two snapshots (T08-015).
//!
//! A door and a mover are a clock and a clip: what the host's will do is known until a script or a
//! player gives the next order. So the replica does not wait for the snapshots (30 a second): it keeps
//! the last few of them and puts every door and mover where the host has it at any tick asked for.
//! The predicted step of the local player asks for the tick the host will take that step on, so a
//! lift carries the player here exactly as it does there.
//!
//! **Stand-in:** an order the host gives (a lift that starts) is known here one trip later; the lift
//! then takes up the part of its way it has already gone at once.

use std::collections::{BTreeMap, VecDeque};

use ss2_core::math::Vec3;
use ss2_sim::EntityId;

use super::GameplayWorld;
use crate::coop::TICK_HZ;
use crate::mechanisms::{DoorRuntime, MoverRuntime};

/// How many snapshots are kept: enough for the steps between two acknowledged ticks.
const KEPT: usize = 8;
/// How far past a snapshot the mechanisms go on when no other one comes, host ticks (one second).
const MAX_AHEAD_TICKS: f64 = 60.0;
/// A mechanism whose own placement is farther than this from the walker does not matter to one
/// replayed step, metres (a lift's platform may be far from its mover's placement).
const REACH: f32 = 60.0;

#[derive(Clone, Debug)]
struct Kept {
    tick: u32,
    doors: BTreeMap<EntityId, DoorRuntime>,
    movers: BTreeMap<EntityId, MoverRuntime>,
    portals: super::portals::Portals,
}

/// The doors and movers of the last snapshots, oldest first.
#[derive(Clone, Debug, Default)]
pub(super) struct MechanismHistory {
    kept: VecDeque<Kept>,
}

fn mover_pose(m: &MoverRuntime) -> (Option<usize>, bool, f32) {
    (m.clip, m.looping, m.elapsed())
}

impl GameplayWorld {
    /// Remember the doors and movers as the snapshot of host tick `tick`, just applied, has them.
    pub(crate) fn replica_keep_mechanisms(&mut self, tick: u32) {
        let kept = &mut self.replica_mechanisms.kept;
        if kept.back().is_some_and(|k| k.tick >= tick) {
            kept.clear();
        }
        kept.push_back(Kept {
            tick,
            doors: self.doors.clone(),
            movers: self.movers.clone(),
            portals: self.flow.portals.clone(),
        });
        while kept.len() > KEPT {
            kept.pop_front();
        }
    }

    /// Put the doors and movers where the host has them at `tick` (a host tick; between two ticks
    /// too). Returns whether any of them moved: the colliders must then be made again. With `near`,
    /// nothing is done unless one that moves is within reach of one of those points.
    pub(crate) fn replica_mechanisms_at(&mut self, tick: f64, near: Option<&[Vec3]>) -> bool {
        let kept = &self.replica_mechanisms.kept;
        let i = kept.partition_point(|k| f64::from(k.tick) <= tick);
        let Some(from) = kept.get(i.saturating_sub(1)) else {
            return false;
        };
        let ahead = (tick - f64::from(from.tick)).clamp(0.0, MAX_AHEAD_TICKS);
        let step = 1.0 / TICK_HZ as f32;
        // T08-085: a portal has nothing to stand on or bump into: only its look moves.
        if near.is_none() {
            self.flow.portals.apply(&from.portals.net());
            self.flow.portals.step(ahead as f32 * step);
        }
        let mut doors = from.doors.clone();
        for door in doors.values_mut() {
            // Tick by tick: a door's state changes on the way.
            for _ in 0..ahead as u32 {
                door.tick(step);
            }
            door.tick(ahead.fract() as f32 * step);
        }
        let mut movers = from.movers.clone();
        for mover in movers.values_mut() {
            mover.tick(ahead as f32 * step);
        }
        let close = |at: Option<Vec3>| match (near, at) {
            (Some(points), Some(at)) => points.iter().any(|p| at.distance(*p) < REACH),
            _ => true,
        };
        let moved = doors.iter().any(|(id, d)| {
            self.doors
                .get(id)
                .is_some_and(|now| now.openness() != d.openness() || now.blocking() != d.blocking())
                && close(self.door_placements.get(id).map(|p| p.position))
        }) || movers.iter().any(|(id, m)| {
            self.movers
                .get(id)
                .is_some_and(|now| mover_pose(now) != mover_pose(m))
                && close(
                    self.model
                        .world_transform(*id)
                        .ok()
                        .map(|t| super::mover_parts::matrix_of(&t).w_axis.truncate()),
                )
        });
        if !moved {
            return false;
        }
        self.doors = doors;
        self.movers = movers;
        self.place_movers();
        true
    }
}
