//! Items, props and doors in a vis box's group (roadmap T04-145, `docs/re/wld-visibility.md`).
//!
//! The original stops drawing the members of a vis box's group once the eye is past the box's cull distance. A level's
//! items, props, doors and portals are members of such groups like its static models: the file names the group of each
//! one's model renderable (`LevelScene::vis_things`, by the entity's serial).
//!
//! **Where it applies.** The renderer judges a placement by its model-to-world matrix
//! (`Renderer::add_vis_placements`), so a thing is given its box only while it stands where the level put it: the first
//! time it is seen at the start of a level is taken as that place, in a game that is loaded only when the level's own
//! copy of the thing is near there ([`VisThings::set_level_places`]). A thing that has moved since (a prop that was pushed
//! or carried and thrown, an item that fell) is not given one, and is drawn as long as it exists. The original's
//! renderable keeps its group when it moves (a move only enters it in another cell of the grid), so this errs on the
//! side of drawing; the cost is a thing that moved a long way from its box being drawn when the original may not.
//! Things made later in the level (a spawner's copy carries the template's serial) are never given a box either. A
//! prop that has broken is drawn as its next phase from the same place, and stays in its group.
//!
//! Only the drawing stops: a hidden door or prop collides, and an item can be picked up, as ever.

use std::collections::BTreeMap;

use ss2_core::math::{Mat4, Vec3};
use ss2_game::entities::GameplayWorld;
use ss2_sim::{EntityId, PropertyValue};

/// How much a transform may differ from the place it was first seen at and still be taken for it: the rounding of a
/// co-op snapshot.
const AT_REST: f32 = 1.0e-3;

/// How far from its marker in the level a thing of a loaded game may stand and still be where the level put it
/// (T12-027), metres: things settle on the ground as a level starts.
const SETTLED: f32 = 5.0;

/// The vis boxes of a level's items, props and doors, and where each stood at the start.
#[derive(Clone, Debug, Default)]
pub(crate) struct VisThings {
    /// The box of each thing in a group, by the entity's serial in the level file.
    boxes: BTreeMap<u32, usize>,
    /// Where each thing stood when it was first seen.
    rest: BTreeMap<EntityId, Mat4>,
    /// Where the level file puts each thing, when the world is not as the level file made it (a loaded game).
    level: Option<BTreeMap<EntityId, Vec3>>,
    /// The start of the level is over: what is seen from now on is new.
    sealed: bool,
}

impl VisThings {
    /// The things of a level whose groups are `boxes` (`LevelScene::vis_things`).
    pub(crate) fn new(boxes: BTreeMap<u32, usize>) -> Self {
        Self {
            boxes,
            rest: BTreeMap::new(),
            level: None,
            sealed: false,
        }
    }

    /// T12-027: a loaded game shows its things where the play had taken them, and has those that were made on the way:
    /// `level`, the world as the level file made it, says which stand where the level put them.
    pub(crate) fn set_level_places(&mut self, level: &GameplayWorld) {
        let model = level.model();
        let place = |id: EntityId| {
            let grouped = matches!(model.get(id, "serial"), Ok(PropertyValue::U32(s)) if self.boxes.contains_key(&s));
            let at = grouped.then(|| model.world_transform(id).ok()).flatten()?;
            Some((id, Vec3::from_array(at.translation)))
        };
        self.level = Some(model.entities().into_iter().filter_map(place).collect());
    }

    /// Whether `entity`, seen first at `transform`, is not where the level put it.
    fn strayed(&self, entity: EntityId, transform: &Mat4) -> bool {
        self.level.as_ref().is_some_and(|level| {
            let at = transform.w_axis.truncate();
            level
                .get(&entity)
                .is_none_or(|place| place.distance(at) > SETTLED)
        })
    }

    /// Whether the level's start is over ([`Self::seal`]).
    pub(crate) fn is_sealed(&self) -> bool {
        self.sealed
    }

    /// The start of the level is over: a thing not seen yet is made later and is in no group.
    pub(crate) fn seal(&mut self) {
        self.sealed = true;
    }

    /// The vis box `entity` is in while it stands at `transform`; `None` when it is in none, has moved, or was made
    /// after the start of the level.
    pub(crate) fn group_of(
        &mut self,
        world: &GameplayWorld,
        entity: EntityId,
        transform: &Mat4,
    ) -> Option<usize> {
        if self.boxes.is_empty() {
            return None;
        }
        let PropertyValue::U32(serial) = world.model().get(entity, "serial").ok()? else {
            return None;
        };
        let group = *self.boxes.get(&serial)?;
        let rest = match self.rest.get(&entity) {
            Some(rest) => *rest,
            None if self.sealed || self.strayed(entity, transform) => return None,
            None => *self.rest.entry(entity).or_insert(*transform),
        };
        transform.abs_diff_eq(rest, AT_REST).then_some(group)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_sim::{Record, RecordValue, Transform};

    /// A world with one health item, serial 7, at (1, 0.5, 2).
    fn one_item() -> (GameplayWorld, EntityId) {
        let mut world = GameplayWorld::new();
        let record = Record {
            placement: Some(Transform::from_translation([1.0, 0.5, 2.0])),
            ..Record::new(4, "SHealthItemMEntity")
        }
        .member("CEntity", "1", RecordValue::Int(7));
        world.spawn_records(&[record]);
        let id = world.alive_items().next().expect("the item").entity;
        (world, id)
    }

    fn moved(m: &Mat4, by: f32) -> Mat4 {
        Mat4::from_translation(ss2_core::math::Vec3::new(by, 0.0, 0.0)) * *m
    }

    #[test]
    fn a_level_without_groups_asks_nothing() {
        let (world, id) = one_item();
        let mut things = VisThings::default();
        assert_eq!(things.group_of(&world, id, &Mat4::IDENTITY), None);
        assert!(things.rest.is_empty());
    }

    #[test]
    fn a_thing_is_in_its_group_where_it_stood_at_the_start() {
        let (world, id) = one_item();
        let at = world.alive_items().next().unwrap().drawn_transform();
        let mut things = VisThings::new(BTreeMap::from([(7, 3), (8, 4)]));
        assert_eq!(things.group_of(&world, id, &at), Some(3));
        things.seal();
        assert!(things.is_sealed());
        assert_eq!(things.group_of(&world, id, &at), Some(3));
        // A snapshot's rounding is still the place.
        assert_eq!(things.group_of(&world, id, &moved(&at, 1.0e-4)), Some(3));
    }

    #[test]
    fn a_thing_that_moved_is_in_no_group() {
        let (world, id) = one_item();
        let at = world.alive_items().next().unwrap().drawn_transform();
        let mut things = VisThings::new(BTreeMap::from([(7, 3)]));
        assert_eq!(things.group_of(&world, id, &at), Some(3));
        things.seal();
        assert_eq!(things.group_of(&world, id, &moved(&at, 0.5)), None);
        // Back where it was: in its group again.
        assert_eq!(things.group_of(&world, id, &at), Some(3));
    }

    /// T12-027: a saved game is loaded with things where the play had taken them: a prop that was thrown across the
    /// level is not in the box it began in, and neither is a copy a spawner had made.
    #[test]
    fn a_loaded_game_takes_the_levels_places_not_the_saved_ones() {
        let (level, id) = one_item();
        let at = level.alive_items().next().unwrap().drawn_transform();
        let mut saved = level.clone();
        let copy = Record {
            placement: Some(Transform::from_translation([1.0, 0.5, 2.0])),
            ..Record::new(5, "SHealthItemMEntity")
        }
        .member("CEntity", "1", RecordValue::Int(7));
        let copy = saved.spawn_records(&[copy]).entities[0].1.unwrap();
        let things = || {
            let mut things = VisThings::new(BTreeMap::from([(7, 3)]));
            things.set_level_places(&level);
            things
        };

        let mut far = things();
        assert_eq!(far.group_of(&saved, id, &moved(&at, 40.0)), None);
        assert_eq!(far.group_of(&saved, copy, &at), None);
        far.seal();
        assert_eq!(far.group_of(&saved, id, &moved(&at, 40.0)), None);
        // Settled a little off its marker, as at any start of the level.
        let mut near = things();
        let settled = moved(&at, 0.5);
        assert_eq!(near.group_of(&saved, id, &settled), Some(3));
        near.seal();
        assert_eq!(near.group_of(&saved, id, &settled), Some(3));
    }

    #[test]
    fn a_thing_made_after_the_start_or_named_by_no_group_is_in_none() {
        let (world, id) = one_item();
        let at = world.alive_items().next().unwrap().drawn_transform();
        // Not in the level's groups.
        let mut other = VisThings::new(BTreeMap::from([(8, 4)]));
        assert_eq!(other.group_of(&world, id, &at), None);
        // First seen once the start is over: made later, with the serial of what it was copied from.
        let mut late = VisThings::new(BTreeMap::from([(7, 3)]));
        late.seal();
        assert_eq!(late.group_of(&world, id, &at), None);
    }
}
