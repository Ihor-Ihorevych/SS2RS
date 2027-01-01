//! What a door collides with (T09-178, T09-177).
//!
//! A door makes a mechanism from the template of its model that its record names, scaled by the
//! record's stretch, and its primitive hulls stop the player and the puppets: the same templates a
//! prop uses ([`crate::prop_hulls`]). A door whose model gives no hull here keeps the box round the
//! model (T07-055).
//!
//! **A moving door** (T09-177). The original keeps the hulls on the door's mechanism in every
//! state, each part's body following the bone of its name while the open animation plays forwards
//! or backwards, so a closing door can be run through while the gap lasts. Here the same: once the
//! app gave the door its skeleton and open clip ([`GameplayWorld::set_door_rig`]), its hulls are
//! posed at its openness, open doors included. A door without them (no animated model, or no hull
//! on a moving bone) blocks at its closed placement until fully open. **Stand-in**: a leaf does
//! not push a body by its own force: the walker steps out of one that moved into it, and one who stands still is moved
//! aside as far as there is room (T07-104).
//!
//! **Standing on a door** (T07-069). A walker whose ground is one of a door's hulls goes with that
//! hull as it moves ([`DoorRiding`]): the hull's own move since the last tick, the same carry a
//! lift's platform gives ([`GameplayWorld::door_rider_on`]). Stand-in: the door's hulls share one
//! collider id, so the hull nearest the feet is taken as the one stood on, and only its
//! translation carries the walker (a swinging leaf does not turn it).
//!
//! **"The door is locked"** (`door-mover-rules.md` section 4): the use prompt of a closed door
//! that is locked or has no detection hull, unless a script switched usage on for it.

use std::sync::Arc;

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_physics::query::{ColliderId, DynamicCollider, PhysMaterialId};
use ss2_physics::spatial::Layers;
use ss2_render_api::skinning::SkeletonData;
use ss2_sim::{EntityId, MemberKey, Record, RecordValue};
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::scene::SkeletalAnimation;

use super::anim_hulls::{BoneHulls, Rig};
use super::{DOOR_COLLIDER_HALF_EXTENTS, GameplayWorld, MacroAnimMode, vec3_member};
use crate::mechanisms::DoorState;
use crate::prop_hulls::{DEFAULT_MECHANISM, PlacedHull, PropMechanism, TemplateHull};
use crate::triggers::{AreaShape, TriggerArea};

/// The layers of a closed door's colliders: [`Layers::BODY`] for the puppets, the shots and the
/// props, and [`Layers::PLATFORM`], the moving layer the player's walking body collides with
/// (`ss2_physics::controller`), as a fixed prop's (`crate::entities_props`). On `BODY` alone the
/// player walked through a closed door that is drawn shut.
const DOOR_LAYERS: Layers = Layers(Layers::BODY.0 | Layers::PLATFORM.0);

/// A body standing on one hull of a door (T07-069): which hull, and where it was when the body
/// last stood on it. Saved with the session (a save without it loads with none).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DoorRiding {
    door: EntityId,
    /// The index among the door's colliders ([`GameplayWorld::door_hull_positions`]).
    hull: usize,
    /// How many there were: another count means another set of hulls, and nothing carries.
    count: usize,
    at: Vec3,
    /// T09-915: the angle of a hung body (`GameplayWorld::swing_hung`) it stood on, when this is that
    /// and not a door: it goes with the turn since, about the body's hinge.
    #[serde(default)]
    swing: Option<f32>,
}

/// A door's stretch, its hulls and what moves them.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct DoorBody {
    stretch: Vec3,
    /// The hulls at the closed placement.
    hulls: Vec<PlacedHull>,
    /// The same as the template has them, and where the door stands.
    template: Vec<TemplateHull>,
    at: Vec3,
    turn: Quat,
    /// The skeleton and open clip, until [`Self::posed`] takes them.
    rig: Option<Arc<Rig>>,
    posed: Option<(BoneHulls, Arc<Rig>)>,
    /// Whether the door has a detection hull: without one no touch opens it.
    pub(super) detector: bool,
    /// What the record says of the detection hull.
    #[serde(default)]
    reach: DoorReach,
    /// The model's box, unstretched, once the app gave it ([`GameplayWorld::set_door_model_bounds`]).
    #[serde(default)]
    model_box: Option<(Vec3, Vec3)>,
}

/// The numbers of a door's detection box (`door-mover-rules.md` section 7).
#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct DoorReach {
    /// `ep_fExtraArea`, metres; negative narrows the box.
    extra: f32,
    /// `ep_fSafetyOffset`, metres: how far past the middle plane a side that is off ends.
    safety: f32,
    /// `ep_bDetectorFront` is stored as 0: nothing detects on the +z side.
    no_front: bool,
    /// `ep_bDetectorBack` is stored as 0: nothing detects on the -z side.
    no_back: bool,
}

impl DoorReach {
    fn of(record: &Record) -> Self {
        let number = |name: &str| match record.find(&MemberKey::named("SDoorProperties", name)) {
            Some(&RecordValue::Float(v)) if v.is_finite() => v as f32,
            _ => 0.0,
        };
        let off = |name: &str| {
            matches!(
                record.find(&MemberKey::named("SDoorProperties", name)),
                Some(RecordValue::Int(0))
            )
        };
        Self {
            extra: number("5"),
            safety: number("18"),
            no_front: off("2"),
            no_back: off("3"),
        }
    }

    /// Whether neither side detects: no hull at all.
    pub(super) fn none(self) -> bool {
        self.no_front && self.no_back
    }

    /// Exactly one side detects.
    #[cfg(test)]
    pub(super) fn one_sided(self) -> bool {
        self.no_front != self.no_back
    }

    /// The side of a one-sided door that detects.
    #[cfg(test)]
    pub(super) fn side(self) -> &'static str {
        if self.no_front { "back" } else { "front" }
    }

    /// The detection box in the door's own axes, from the model's (stretched) box; `None` when it
    /// has no depth.
    fn area(self, mut min: Vec3, mut max: Vec3) -> Option<(Vec3, Vec3)> {
        let e = self.extra;
        min.x -= e;
        max.x += e;
        let width = max.x - min.x;
        max.z = if self.no_front {
            -self.safety
        } else {
            max.z.max(width) + e
        };
        min.z = if self.no_back {
            self.safety
        } else {
            min.z.min(-width) - e
        };
        (max.z - min.z > 0.0).then_some((min, max))
    }
}

impl DoorBody {
    /// The body of the door `record` places, its hulls still to be read.
    pub(super) fn of(record: &Record) -> Self {
        Self {
            stretch: vec3_member(record, "SDoorProperties", "11")
                .filter(|s| s.is_finite() && s.min_element() > 0.0)
                .unwrap_or(Vec3::ONE),
            hulls: Vec::new(),
            template: Vec::new(),
            at: Vec3::ZERO,
            turn: Quat::IDENTITY,
            rig: None,
            posed: None,
            detector: false,
            reach: DoorReach::of(record),
            model_box: None,
        }
    }

    /// Put the hulls on the bones, once both the template and the rig are here.
    fn pose(&mut self) {
        if let Some(rig) = &self.rig
            && let Some(posed) = BoneHulls::of(self.template.clone(), rig)
        {
            self.posed = Some((posed, Arc::clone(rig)));
            self.rig = None;
        }
    }

    /// The hulls `openness` of the way through the open clip; `None` when nothing moves them.
    fn hulls_at(&self, openness: f32) -> Option<impl Iterator<Item = PlacedHull> + '_> {
        let (posed, rig) = self.posed.as_ref()?;
        let matrix = Mat4::from_scale_rotation_translation(self.stretch, self.turn, self.at);
        let clip = rig
            .animations
            .first()
            .map(|c| (c.name.as_str(), openness * c.duration, MacroAnimMode::Stay));
        Some(posed.placed(matrix, clip))
    }

    /// The record's numbers for the detection hull.
    pub(super) fn reach(&self) -> DoorReach {
        self.reach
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
                (body.at, body.turn) = (translation, rotation);
                body.template = mechanism.hulls;
                body.pose();
            }
        }
    }

    /// The box of door `id`'s model (in the model's own axes, unstretched): its collider where
    /// the model gives no hull, and its detection hull, a box built from it and the record
    /// (`door-mover-rules.md` section 7) in place of the ball a door has until then. The box is
    /// turned as the door was placed, not as its leaf moves. A box with a size that is not a
    /// finite number is ignored.
    pub fn set_door_model_bounds(&mut self, id: EntityId, min: Vec3, max: Vec3) {
        if !min.is_finite() || !max.is_finite() || !(max - min).cmpgt(Vec3::ZERO).all() {
            return;
        }
        self.set_door_collider_half_extents(id, (max - min) * 0.5);
        let Ok(placed) = self.model.world_transform(id) else {
            return;
        };
        let Some(players_only) = self.doors.get(&id).map(|d| d.players_only) else {
            return;
        };
        let Some(body) = self.door_bodies.get_mut(&id) else {
            return;
        };
        body.model_box = Some((min, max));
        if body.reach.none() {
            return;
        }
        let area = body.reach.area(min * body.stretch, max * body.stretch);
        body.detector = area.is_some();
        let Some((low, high)) = area else {
            self.triggers.remove_area(id);
            return;
        };
        let [x, y, z, w] = placed.rotation;
        let rotation = Quat::from_xyzw(x, y, z, w);
        // An extra area below the model's own width turns the width round; take its size.
        let half_extents = ((high - low) * 0.5).abs();
        let centre = Vec3::from_array(placed.translation) + rotation * ((low + high) * 0.5);
        let mut area = TriggerArea::new(centre, half_extents.length());
        area.shape = AreaShape::Box {
            half_extents,
            rotation,
        };
        area.target = Some(id);
        area.players_only = players_only;
        area.door = true;
        area.last_activator = self.triggers.area(id).and_then(|a| a.last_activator);
        self.triggers.add_area(id, area);
    }

    /// Give the doors of `next`, the same level put back, the model boxes this world's doors had.
    pub(super) fn carry_door_boxes(&self, next: &mut Self) {
        for (&id, body) in &self.door_bodies {
            if let Some((min, max)) = body.model_box {
                next.set_door_model_bounds(id, min, max);
            }
        }
    }

    /// The skeleton of door `id`'s drawn model and its open animation: its hulls follow them from
    /// now on. Ignored for a door that was never spawned.
    pub fn set_door_rig(
        &mut self,
        id: EntityId,
        skeleton: &SkeletonData,
        open: &SkeletalAnimation,
    ) {
        if let Some(body) = self.door_bodies.get_mut(&id) {
            body.posed = None;
            body.rig = Some(Arc::new(Rig {
                skeleton: skeleton.clone(),
                animations: vec![open.clone()],
            }));
            body.pose();
        }
    }

    /// Where each collider of door `id` is now, in the order [`Self::door_colliders`] gives them.
    fn door_hull_positions(&self, id: EntityId) -> Vec<Vec3> {
        self.door_colliders()
            .filter(|c| c.id == ColliderId(id.to_u64()))
            .map(|c| c.position)
            .collect()
    }

    /// The riding of a body whose feet are at `feet` on the moving collider `ground`, when that is
    /// a door's (T07-069); `None` for any other collider and for no collider.
    #[must_use]
    pub(crate) fn door_rider_on(
        &self,
        ground: Option<ColliderId>,
        feet: Vec3,
    ) -> Option<DoorRiding> {
        let door = EntityId::from_u64(ground?.0);
        if let Some((swing, _, _)) = self.props.get(&door).and_then(|p| p.hung.as_ref()) {
            return Some(DoorRiding {
                door,
                hull: 0,
                count: 0,
                at: feet,
                swing: Some(swing.angle()),
            });
        }
        if !self.doors.contains_key(&door) {
            return None;
        }
        let positions = self.door_hull_positions(door);
        let (hull, at) = positions.iter().copied().enumerate().min_by(|a, b| {
            a.1.distance_squared(feet)
                .total_cmp(&b.1.distance_squared(feet))
        })?;
        Some(DoorRiding {
            door,
            hull,
            count: positions.len(),
            at,
            swing: None,
        })
    }

    /// Where a body that stood at `feet` on a door's hull ([`DoorRiding`]) is now that the hull
    /// has moved, and the riding to keep. `None` when the door's hulls are not the same set
    /// any more, or the move is not finite.
    #[must_use]
    pub(crate) fn carry_door_rider(
        &self,
        riding: DoorRiding,
        feet: Vec3,
    ) -> Option<(Vec3, DoorRiding)> {
        if let Some(then) = riding.swing {
            // T09-915: a hung body turns about its hinge, and so does what stands on it.
            let (swing, _, _) = self.props.get(&riding.door)?.hung.as_ref()?;
            let to = swing.carried(feet, then);
            return to.is_finite().then_some((
                to,
                DoorRiding {
                    swing: Some(swing.angle()),
                    ..riding
                },
            ));
        }
        let positions = self.door_hull_positions(riding.door);
        if positions.len() != riding.count {
            return None;
        }
        let now = *positions.get(riding.hull)?;
        let to = feet + (now - riding.at);
        to.is_finite()
            .then_some((to, DoorRiding { at: now, ..riding }))
    }

    /// The collider ids of the doors that have colliders, ascending: what a puppet's floor probe takes for a
    /// door's top (T09-132).
    pub(super) fn door_floor_ids(&self) -> Vec<u64> {
        if !self.door_collision {
            return Vec::new();
        }
        self.doors
            .keys()
            .map(|id| id.to_u64())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    /// T09-132: every puppet that stood on a door's hull at the end of the last AI tick goes with that hull's
    /// move since, as the walker does ([`Self::door_rider_on`], the same stand-in).
    pub(super) fn carry_puppet_door_riders(&mut self) {
        let riders: Vec<(EntityId, DoorRiding)> = self
            .puppets
            .values()
            .filter(|p| p.present() && p.walks_on_ground())
            .filter_map(|p| Some((p.entity, p.door_riding?)))
            .collect();
        for (id, riding) in riders {
            let Some(puppet) = self.puppets.get(&id) else {
                continue;
            };
            let carried = self.carry_door_rider(riding, puppet.position);
            let Some(puppet) = self.puppets.get_mut(&id) else {
                continue;
            };
            let Some((to, riding)) = carried else {
                // T09-855: the hulls it stood on are gone, so it looks for its floor.
                puppet.door_riding = None;
                puppet.ground.unsettle();
                continue;
            };
            puppet.door_riding = Some(riding);
            if to != puppet.position {
                super::place_puppet(&mut self.model, puppet, to, 0.0);
                puppet.ground.carried_to(puppet.position);
            }
        }
    }

    /// T09-132: which door each puppet stands on now, for the next tick's
    /// [`Self::carry_puppet_door_riders`].
    pub(super) fn note_puppet_door_riders(&mut self) {
        if self.doors.is_empty() {
            return;
        }
        let standing: Vec<(EntityId, Option<DoorRiding>)> = self
            .puppets
            .values()
            .map(|p| {
                let door = p
                    .ground
                    .door()
                    .filter(|_| p.present() && p.walks_on_ground());
                let riding =
                    door.and_then(|door| self.door_rider_on(Some(ColliderId(door)), p.position));
                (p.entity, riding)
            })
            .collect();
        for (id, riding) in standing {
            if let Some(puppet) = self.puppets.get_mut(&id) {
                puppet.door_riding = riding;
            }
        }
    }

    /// Whether the view ray that hit `collider` rests on a door that answers the use key with
    /// "The door is locked".
    #[must_use]
    pub fn locked_door(&self, collider: ColliderId) -> bool {
        self.doors.iter().any(|(&id, door)| {
            id.to_u64() == collider.0
                && door.state == DoorState::Closed
                && (door.locked || self.door_bodies.get(&id).is_some_and(|b| !b.detector))
                && !self.usage_enabled(id)
        })
    }

    /// The hulls door `id` collides with when closed. Empty before
    /// [`Self::resolve_enemy_attacks`] has read the models, and for a model that gives none.
    #[must_use]
    pub fn door_hulls(&self, id: EntityId) -> &[PlacedHull] {
        self.door_bodies
            .get(&id)
            .map_or(&[], |b| b.hulls.as_slice())
    }

    /// What every door collides with once [`Self::set_door_collision`] turned doors on: its
    /// mechanism's hulls where its animation has them now. A door whose hulls nothing moves
    /// collides with them at the closed placement, or with the box of
    /// [`Self::set_door_collider_half_extents`] where the model gives none, until it is fully open
    /// ([`crate::mechanisms::DoorRuntime::blocking`]).
    pub(super) fn door_colliders(&self) -> impl Iterator<Item = DynamicCollider> + '_ {
        self.doors
            .iter()
            .filter(|&(id, _)| {
                self.door_collision && self.door_resolved.get(id).copied().unwrap_or(true)
            })
            .flat_map(|(&id, door)| {
                let collider = move |shape, position| DynamicCollider {
                    id: ColliderId(id.to_u64()),
                    layers: DOOR_LAYERS,
                    shape,
                    position,
                    material: PhysMaterialId::default(),
                };
                let moving = self
                    .door_bodies
                    .get(&id)
                    .and_then(|b| b.hulls_at(door.openness()));
                let still = moving.is_none() && door.blocking();
                let hulls = if still { self.door_hulls(id) } else { &[] };
                let fallback = self
                    .door_placements
                    .get(&id)
                    .filter(|_| still && hulls.is_empty())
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
                    .chain(
                        moving
                            .into_iter()
                            .flatten()
                            .map(move |h| collider(h.shape(), h.position)),
                    )
            })
    }
}

#[cfg(test)]
#[path = "entities_doors_tests.rs"]
mod tests;

#[cfg(test)]
impl GameplayWorld {
    /// T08-071 harness: a door whose one leaf, a box of half extents `half` standing on `at`, slides
    /// `slide` metres along +X in one second when it opens. It collides as a level's door does.
    pub(crate) fn test_add_sliding_door(&mut self, id: EntityId, at: Vec3, half: Vec3, slide: f32) {
        use ss2_render_api::skinning::{BoneTransform, SkeletonBone};
        use ss2_world::scene::{AnimKey, BoneTrack};

        let mut body = DoorBody {
            stretch: Vec3::ONE,
            hulls: Vec::new(),
            template: vec![TemplateHull {
                kind: crate::prop_hulls::HullKind::Box { half },
                position: Vec3::new(0.0, half.y, 0.0),
                rotation: Quat::IDENTITY,
                part: "Leaf".to_string(),
                body: true,
                hinged: false,
            }],
            at,
            turn: Quat::IDENTITY,
            rig: None,
            posed: None,
            detector: false,
            reach: DoorReach::default(),
            model_box: None,
        };
        body.pose();
        self.door_bodies.insert(id, body);
        self.doors.insert(
            id,
            crate::mechanisms::DoorRuntime::new(false, 1000.0, false),
        );
        self.set_door_collision(true);
        let skeleton = SkeletonData::new(vec![SkeletonBone {
            id: 0,
            parent: None,
            rest: BoneTransform::IDENTITY,
            inverse_bind: Mat4::IDENTITY,
        }])
        .and_then(|s| s.with_bone_names(["Leaf"]))
        .expect("one bone");
        let key = |time: f32, x: f32| AnimKey {
            time,
            value: [x, 0.0, 0.0],
        };
        let open = SkeletalAnimation {
            name: "Open".into(),
            duration: 1.0,
            tracks: vec![BoneTrack {
                bone: 0,
                translations: vec![key(0.0, 0.0), key(1.0, slide)],
                rotations: Vec::new(),
            }],
        };
        self.set_door_rig(id, &skeleton, &open);
    }
}

#[cfg(test)]
impl GameplayWorld {
    /// T08-071 harness: the door `id` starts to close.
    pub(crate) fn test_close_door(&mut self, id: EntityId) {
        if let Some(d) = self.doors.get_mut(&id) {
            d.locked = false;
            d.do_closing();
        }
    }
}
