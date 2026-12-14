//! What a closed door collides with (T09-178).
//!
//! A door makes a mechanism from the template of its model that its record names, scaled by the
//! record's stretch, and its primitive hulls stop the player and the puppets: the same templates a
//! prop uses ([`crate::prop_hulls`]). A door whose model gives no hull here keeps the box round the
//! model (T07-055).

use ss2_core::math::{Quat, Vec3};
use ss2_physics::query::{ColliderId, DynamicCollider, PhysMaterialId};
use ss2_physics::spatial::Layers;
use ss2_sim::{EntityId, Record};
use ss2_vfs::{Vfs, VfsPath};

use super::{DOOR_COLLIDER_HALF_EXTENTS, GameplayWorld, vec3_member};
use crate::prop_hulls::{DEFAULT_MECHANISM, PlacedHull, PropMechanism};

/// The layers of a closed door's colliders: [`Layers::BODY`] for the puppets, the shots and the
/// props, and [`Layers::PLATFORM`], the moving layer the player's walking body collides with
/// (`ss2_physics::controller`), as a fixed prop's (`crate::entities_props`). On `BODY` alone the
/// player walked through a closed door that is drawn shut.
const DOOR_LAYERS: Layers = Layers(Layers::BODY.0 | Layers::PLATFORM.0);

/// A door's stretch and the hulls it has when closed.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct DoorBody {
    stretch: Vec3,
    hulls: Vec<PlacedHull>,
}

impl DoorBody {
    /// The body of the door `record` places, its hulls still to be read.
    pub(super) fn of(record: &Record) -> Self {
        Self {
            stretch: vec3_member(record, "SDoorProperties", "11")
                .filter(|s| s.is_finite() && s.min_element() > 0.0)
                .unwrap_or(Vec3::ONE),
            hulls: Vec::new(),
        }
    }

    /// The record's stretch: what the model and its mechanism are made at.
    pub(super) fn stretch(&self) -> Vec3 {
        self.stretch
    }
}

impl GameplayWorld {
    /// Read the mechanism of every door's model from `vfs` and place its hulls. Called by
    /// [`Self::resolve_enemy_attacks`].
    pub fn resolve_doors(&mut self, vfs: &dyn Vfs) {
        let file = |path: &str| vfs.read(&VfsPath::new(path).ok()?).ok();
        let ids: Vec<EntityId> = self.door_bodies.keys().copied().collect();
        for id in ids {
            let Some(path) = self
                .door_placements
                .get(&id)
                .and_then(|p| p.model_path.clone())
            else {
                continue;
            };
            let name = self
                .property_text(id, "mechanism")
                .unwrap_or_else(|| DEFAULT_MECHANISM.to_string());
            let Some(Ok(mechanism)) =
                file(&path).map(|bytes| PropMechanism::read(&bytes, &name, &file))
            else {
                continue;
            };
            let Ok(world) = self.model.world_transform(id) else {
                continue;
            };
            let [x, y, z, w] = world.rotation;
            let rotation = Quat::from_xyzw(x, y, z, w);
            let translation = Vec3::from_array(world.translation);
            if let Some(body) = self.door_bodies.get_mut(&id) {
                body.hulls = mechanism
                    .hulls
                    .iter()
                    .map(|h| h.place_stretched(translation, rotation, body.stretch))
                    .collect();
            }
        }
    }

    /// The hulls door `id` collides with when closed. Empty before
    /// [`Self::resolve_enemy_attacks`] has read the models, and for a model that gives none.
    #[must_use]
    pub fn door_hulls(&self, id: EntityId) -> &[PlacedHull] {
        self.door_bodies
            .get(&id)
            .map_or(&[], |b| b.hulls.as_slice())
    }

    /// What every door that is not open collides with ([`crate::mechanisms::DoorRuntime::
    /// blocking`]), once [`Self::set_door_collision`] turned doors on: its mechanism's hulls, or
    /// the box of [`Self::set_door_collider_half_extents`] where the model gives none.
    pub(super) fn door_colliders(&self) -> impl Iterator<Item = DynamicCollider> + '_ {
        self.doors
            .iter()
            .filter(|&(id, door)| {
                self.door_collision
                    && door.blocking()
                    && self.door_resolved.get(id).copied().unwrap_or(true)
            })
            .flat_map(|(&id, _)| {
                let collider = move |shape, position| DynamicCollider {
                    id: ColliderId(id.to_u64()),
                    layers: DOOR_LAYERS,
                    shape,
                    position,
                    material: PhysMaterialId::default(),
                };
                let hulls = self.door_hulls(id);
                let fallback = self
                    .door_placements
                    .get(&id)
                    .filter(|_| hulls.is_empty())
                    .map(|p| {
                        let half_extents = self
                            .door_collider_half_extents
                            .get(&id)
                            .copied()
                            .unwrap_or(DOOR_COLLIDER_HALF_EXTENTS);
                        collider(ss2_physics::query::Shape::Box { half_extents }, p.position)
                    });
                hulls
                    .iter()
                    .map(move |h| collider(h.shape(), h.position))
                    .chain(fallback)
            })
    }
}
