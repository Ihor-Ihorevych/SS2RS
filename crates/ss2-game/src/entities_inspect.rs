//! What a developer's layers and `inspect` read of the world (roadmap T11-005). Nothing here
//! changes it.

use ss2_core::math::Vec3;
use ss2_sim::World;
use ss2_world::nav::NavMesh;

use super::{EntityId, GameplayWorld};

/// How far off the view ray, as a share of the distance, an entity still counts as looked at.
const LOOK_SLOPE: f32 = 0.1;

/// One entity as a developer sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct Inspected {
    /// The entity.
    pub id: EntityId,
    /// Its class.
    pub class: String,
    /// Its editor name; empty when it has none.
    pub name: String,
    /// Where it is now.
    pub position: Vec3,
}

impl GameplayWorld {
    /// The level's navigation mesh, if it has one.
    #[must_use]
    pub fn nav_mesh(&self) -> Option<&NavMesh> {
        self.nav.as_ref().map(ss2_world::nav::NavGraph::mesh)
    }

    fn inspected(&self, id: EntityId) -> Option<Inspected> {
        let world = self.model.world();
        let class = world.class_of(id).ok()?;
        let at = self.model.world_transform(id).ok()?.translation;
        let position = self
            .puppets
            .get(&id)
            .map_or_else(|| Vec3::from_array(at), |p| p.position);
        Some(Inspected {
            id,
            class: world.registry().class_name(class)?.to_owned(),
            name: self.entity_name(id).unwrap_or_default().to_owned(),
            position,
        })
    }

    /// The entities within `reach` of `centre`, nearest first. One with no placement of its own
    /// (it stands at the world's origin) is left out.
    #[must_use]
    pub fn inspect_near(&self, centre: Vec3, reach: f32) -> Vec<Inspected> {
        let mut near: Vec<Inspected> = self
            .model
            .entities()
            .into_iter()
            .filter_map(|id| self.inspected(id))
            .filter(|e| e.position != Vec3::ZERO && e.position.distance(centre) <= reach)
            .collect();
        near.sort_by(|a, b| {
            let (da, db) = (
                a.position.distance_squared(centre),
                b.position.distance_squared(centre),
            );
            da.total_cmp(&db)
        });
        near
    }

    /// The entity the view from `eye` along `forward` (unit) rests on, within `reach`. Walls do
    /// not hide one.
    #[must_use]
    pub fn inspect_looked_at(&self, eye: Vec3, forward: Vec3, reach: f32) -> Option<Inspected> {
        self.inspect_near(eye, reach)
            .into_iter()
            .filter_map(|e| {
                // A puppet is looked at about its middle, not its feet.
                let middle = self.puppets.get(&e.id).map_or(e.position, |p| {
                    e.position + Vec3::Y * (p.hull.top + p.hull.bottom) * 0.5
                });
                let to = middle - eye;
                let along = to.dot(forward);
                let off = (to - forward * along).length() / along;
                (along > 0.5 && off < LOOK_SLOPE).then_some((off, e))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, e)| e)
    }
}

#[cfg(test)]
mod tests {
    use ss2_core::math::Vec3;

    use crate::entities::GameplayWorld;
    use crate::entities::tests::puppet_record;

    #[test]
    fn the_entity_in_the_view_is_named_with_its_class() {
        let mut world = GameplayWorld::new();
        let mut record = puppet_record(7, 100, 100, 0, 0);
        record.name = "Guard".to_owned();
        world.spawn_records(&[record]);
        let at = world.alive_puppets().next().unwrap().position;
        let eye = at + Vec3::new(0.0, 1.0, 5.0);
        let seen = world.inspect_looked_at(eye, Vec3::NEG_Z, 40.0).unwrap();
        assert_eq!(seen.class, "SLeggedCharacterEntity");
        assert_eq!(seen.name, "Guard");
        assert_eq!(world.inspect_looked_at(eye, Vec3::Z, 40.0), None);
        assert_eq!(world.inspect_near(eye, 2.0), []);
        assert_eq!(world.inspect_near(eye, 40.0).len(), 1);
    }
}
