//! Where the moving colliders were at a past tick of the host (T08-042, T08-144): what a guest's shot is judged against.

use std::collections::BTreeSet;

use ss2_physics::moving::{AssemblyKey, Moving};
use ss2_physics::query::{ColliderId, DynamicCollider, QueryWorld};

/// The moving colliders of one tick. The boxes of the lifts and of the scenery that is set apart are shared with the
/// ticks before and after it, unless they have moved between them.
#[derive(Debug, Default)]
pub struct Past {
    loose: Vec<DynamicCollider>,
    parts: Moving,
}

impl Past {
    /// Of `loose` colliders and the assemblies of `parts`.
    #[must_use]
    pub fn new(loose: Vec<DynamicCollider>, parts: &Moving) -> Self {
        Self {
            loose,
            parts: parts.assemblies(),
        }
    }

    /// All of them.
    pub fn colliders(&self) -> impl Iterator<Item = &DynamicCollider> {
        self.loose.iter().chain(self.parts.iter())
    }

    /// Those that are not of an assembly.
    pub(crate) fn loose(&self) -> &[DynamicCollider] {
        &self.loose
    }

    /// The loose ones and the assemblies `loose` and `part` pick.
    pub(crate) fn only(
        &self,
        loose: impl Fn(&DynamicCollider) -> bool,
        part: impl Fn(&AssemblyKey) -> bool,
    ) -> Self {
        let mut parts = self.parts.assemblies();
        parts.retain_assemblies(part);
        Self {
            loose: self.loose.iter().filter(|c| loose(c)).copied().collect(),
            parts,
        }
    }

    /// Them as the moving colliders of a world.
    pub(crate) fn moving(&self) -> Moving {
        let mut moving = self.parts.assemblies();
        moving.set_loose(self.loose.clone());
        moving
    }

    /// A world of those with one of `ids`, and of `others`.
    pub(crate) fn world_of(
        &self,
        ids: &BTreeSet<ColliderId>,
        others: impl Iterator<Item = DynamicCollider>,
    ) -> QueryWorld {
        let mut past = self.only(
            |c| ids.contains(&c.id),
            |part| part.id.is_some_and(|id| ids.contains(&id)),
        );
        past.loose.extend(others);
        let mut world = QueryWorld::new();
        *world.moving_mut() = past.parts;
        world.moving_mut().set_loose(past.loose);
        world
    }
}
