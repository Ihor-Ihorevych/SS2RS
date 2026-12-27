//! The player's "use" (roadmap T09-027b): scripts switch usage on for a static model, a door or
//! a puppet (`EnableUsage`), the player looks at it from at most [`USAGE_DISTANCE`] away and
//! presses the use key, and the entity gets the `Used` event its scripts wait for.

use ss2_core::math::Vec3;
use ss2_sim::EntityId;

use super::GameplayWorld;

/// How far the use action reaches (`ggp_fUsageDistance`, `docs/re/player-rules.md`).
pub const USAGE_DISTANCE: f32 = 4.0;

/// An entity the player can use now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UsageTarget {
    /// The entity.
    pub entity: EntityId,
    /// Where it is.
    pub position: Vec3,
}

impl GameplayWorld {
    /// Every entity usage is on for and that is still there to be seen.
    #[must_use]
    pub fn usage_targets(&self) -> Vec<UsageTarget> {
        self.flow
            .usage
            .iter()
            .filter(|&&id| !self.is_hidden(id) && !self.is_broken_prop(id))
            .filter_map(|&entity| {
                Some(UsageTarget {
                    entity,
                    position: self.entity_position(entity)?,
                })
            })
            .collect()
    }

    /// The serial (`CEntity.1`) of a static model the level placed: how its drawn placement, and so its size, is found. It looks
    /// through all of them.
    pub(crate) fn static_serial_of(&self, id: EntityId) -> Option<u32> {
        let mut placed = self.flow.static_serial.iter();
        placed.find_map(|(&serial, &entity)| (entity == id).then_some(serial))
    }

    /// Whether `id` is a prop that is broken and gone (T09-807: the use bit put it in the list).
    fn is_broken_prop(&self, id: EntityId) -> bool {
        self.props.get(&id).is_some_and(|p| !p.present())
    }

    /// The player used `id`: its scripts get `Used`. `false` when usage is not on for it.
    pub fn use_entity(&mut self, id: EntityId) -> bool {
        if !self.usage_enabled(id) || self.is_hidden(id) {
            return false;
        }
        self.raise_spawner_event("Used", id);
        true
    }
}

#[cfg(test)]
#[path = "entities_use_tests.rs"]
mod tests;
