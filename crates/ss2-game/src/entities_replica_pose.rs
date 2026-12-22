//! The replica's puppets placed from outside (T08-042): the interpolation of remote entities
//! moves them between two snapshots, so the client needs to find a puppet by the host's id and
//! set where it stands.

use ss2_core::math::{Mat4, Vec3};
use ss2_sim::EntityId;

use super::GameplayWorld;

impl GameplayWorld {
    /// The puppet of this world that stands for the host's entity `host` (a replica; level-placed
    /// puppets keep the host's id).
    #[must_use]
    pub fn replica_puppet_id(&self, host: EntityId) -> Option<EntityId> {
        if let Some(&local) = self.replica_ids.get(&host.to_u64()) {
            return Some(local);
        }
        self.puppets.contains_key(&host).then_some(host)
    }

    /// Put the replica's puppet `host` at `position` with `transform` (the interpolated pose of
    /// the render time). `false` when there is no such puppet.
    pub fn replica_place_puppet(
        &mut self,
        host: EntityId,
        position: Vec3,
        transform: Mat4,
    ) -> bool {
        let Some(local) = self.replica_puppet_id(host) else {
            return false;
        };
        let Some(p) = self.puppets.get_mut(&local) else {
            return false;
        };
        p.position = position;
        p.model_transform = transform;
        true
    }

    /// Move the replica's puppet `host` to `position` alone (the pose of a predicted step, T08-071)
    /// and give back where it stood.
    pub fn replica_set_puppet_position(&mut self, host: EntityId, position: Vec3) -> Option<Vec3> {
        self.replica_set_puppet_pose(host, position, false)
    }

    /// [`Self::replica_set_puppet_position`]; `guess`: the pose is carried past the newest snapshot, so
    /// the predicted step shoves that body itself (a snapshot's pose is shoved already).
    pub fn replica_set_puppet_pose(
        &mut self,
        host: EntityId,
        position: Vec3,
        guess: bool,
    ) -> Option<Vec3> {
        let local = self.replica_puppet_id(host)?;
        if guess {
            self.replica_shovable.insert(local);
        } else {
            self.replica_shovable.remove(&local);
        }
        let p = self.puppets.get_mut(&local)?;
        Some(std::mem::replace(&mut p.position, position))
    }
}
