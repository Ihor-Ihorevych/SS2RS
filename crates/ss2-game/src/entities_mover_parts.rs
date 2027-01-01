//! The placements a mover carries (roadmap T07-059, follow-up to T07-057): a lift's visible platform
//! and its collision at their live placement.
//!
//! T07-057 made a mover's own placement follow its recorded motion path and every entity the data
//! parents to it follow through the generic parent tree. The level scene, though, bakes each static
//! model placement once (`ss2_world::load`), so what the player sees and stands on stayed at the
//! default placement. The fix has three parts:
//!
//! - **Which placements.** [`mover_child_serials`] reads a level's records and returns the serial
//!   (`CEntity.1`) of every static model entity whose chain of parents reaches an
//!   `SAnimatedMoverEntity` (the parent may be another carried entity: a platform with a railing
//!   parented to it is carried as a whole). The app takes exactly these placements out of the
//!   baked batches and the static collision (`ss2_world::scene::LevelScene::detach_entities`,
//!   `ss2-app`'s `GameData::load`).
//! - **Where they are now.** [`GameplayWorld::register_mover_parts`] pairs each detached placement
//!   with its entity (by serial) and remembers the entity's rest world placement, taken when the
//!   level was spawned. A part's live matrix ([`GameplayWorld::mover_part_matrix`]) is the entity's
//!   live world placement times the inverse of its rest one (how far the mover has carried it),
//!   applied to the matrix the placement was baked with. That keeps the placement's own scale and
//!   any small difference between the record's placement and the baked one out of the question:
//!   only the motion is applied.
//! - **What it collides with.** [`GameplayWorld::colliders`] adds boxes for every part that has collision
//!   to the moving colliders, on [`Layers::PLATFORM`] (the layer the walking body collides with).
//!   **Labelled simplification:** the physics world moves boxes, not triangle meshes, so each model's
//!   collision mesh becomes a handful of boxes ([`ss2_world::solid_boxes::solid_boxes`]: the mesh cut
//!   into a grid, each cell keeping the tight box of the geometry in it, neighbours merged), computed
//!   once per model and moved and turned by the part's live matrix ([`placed_box`]). A hollow carried model stays hollow; a
//!   curved surface is a staircase whose steps are at most a 24th of the model's longest side.
//! - **What stands on them** (T07-061). A puppet's floor probe ([`crate::ground`]) takes a part's
//!   box for a floor and remembers which part ([`Riding`]); an item's body that comes to rest on
//!   one does too. Every tick the part's motion since ([`GameplayWorld::mover_part_matrix`] now
//!   against then) carries them: the place a puppet is drawn and hit at, and the place an item is
//!   drawn and picked up at. An item and a loose prop
//!   (T09-248) go along only as far as friction takes them ([`crate::free_body::FreeBody`]). The player's walker rides one too (T07-056: `PlaySession` carries it
//!   by `ss2_physics::controller::Walker::ride`, a slide that cannot go through a wall). The level data parents no door, puppet, item or spawner to a mover
//!   (none in any campaign or multiplayer level), so standing on a part is the only way anything
//!   rides one.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ss2_core::crew::{KEPT, in_order};
use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_physics::moving::{AssemblyKey, Roster};
use ss2_physics::query::{ColliderId, DynamicCollider, PhysMaterialId, Shape};
use ss2_physics::spatial::Layers;
use ss2_render_api::Aabb;
use ss2_sim::{EntityId, Record, RecordValue, SpawnReport, Transform};
use ss2_world::scene::{CollisionData, LevelScene};
use ss2_world::solid_boxes::solid_boxes;

use super::GameplayWorld;

/// The class a mover is spawned from.
const MOVER_CLASS: &str = "SAnimatedMoverEntity";
/// The class of a static model placement.
const STATIC_MODEL_CLASS: &str = "CStaticModelEntity";
/// Collider ids of mover parts start here, far above the entity ids the doors use (`EntityId::to_u64`);
/// part `i`'s box `b` is `PART_COLLIDER_BASE + i * BOXES_PER_PART + b`.
const PART_COLLIDER_BASE: u64 = 1 << 62;
/// The most boxes one part's model may become, and the id room each part has.
const BOXES_PER_PART: u64 = 256;
/// Grid cells along a carried model's longest side when its collision becomes boxes.
const BOX_GRID_CELLS: usize = 24;
/// A box that is flat (a floor is a plane) still gets this much half-thickness.
const MIN_HALF_EXTENT: f32 = 0.02;
/// A part's axis this close to one of the world's (the cosine) is along it.
const ALIGNED: f32 = 0.9999;

/// The serial (`CEntity.1`) a record's entity has, when it has one.
pub(super) fn serial_of(record: &Record) -> Option<u32> {
    record
        .members
        .iter()
        .find(|m| m.owner == "CEntity" && m.name == "1")
        .and_then(|m| match m.value {
            RecordValue::Int(v) => u32::try_from(v).ok(),
            _ => None,
        })
}

/// Whether the parents of `record` lead to a mover (the bound keeps a malformed parent cycle from looping).
pub(super) fn has_mover_ancestor(records: &[Record], record: &Record) -> bool {
    let by_id: std::collections::BTreeMap<u32, &Record> =
        records.iter().map(|r| (r.id, r)).collect();
    let mut up = record.parent;
    for _ in 0..=records.len() {
        let Some(parent) = up.and_then(|p| by_id.get(&p)) else {
            return false;
        };
        if parent.class == MOVER_CLASS {
            return true;
        }
        up = parent.parent;
    }
    false
}

/// For every static model record whose parents lead to a mover: its index in `records` and its serial.
fn carried_static_models(records: &[Record]) -> Vec<(usize, u32)> {
    let by_id: std::collections::BTreeMap<u32, &Record> =
        records.iter().map(|r| (r.id, r)).collect();
    let mut out = Vec::new();
    for (index, record) in records.iter().enumerate() {
        if record.class != STATIC_MODEL_CLASS {
            continue;
        }
        let Some(serial) = serial_of(record) else {
            continue;
        };
        // Walk up the parents; the bound keeps a (malformed) parent cycle from looping.
        let mut up = record.parent;
        let mut steps = 0;
        while let Some(parent) = up.and_then(|p| by_id.get(&p)) {
            if parent.class == MOVER_CLASS {
                out.push((index, serial));
                break;
            }
            steps += 1;
            if steps > records.len() {
                break;
            }
            up = parent.parent;
        }
    }
    out
}

/// The serials (`CEntity.1`) of the static model entities a level's data parents to a mover, directly
/// or through other parents: the placements a lift carries (module docs).
#[must_use]
pub fn mover_child_serials(records: &[Record]) -> BTreeSet<u32> {
    carried_static_models(records)
        .into_iter()
        .map(|(_, serial)| serial)
        .collect()
}

/// The detached placement a moving collider is a box of (T07-061), `None` for any other collider. A
/// part of scenery that breaks is hit as its entity (T09-163) and is not found here.
#[must_use]
pub(crate) fn mover_part_of_collider(id: ColliderId) -> Option<usize> {
    let offset = id.0.checked_sub(PART_COLLIDER_BASE)?;
    usize::try_from(offset / BOXES_PER_PART).ok()
}

/// A puppet that stood on something that moves, where it stood and where that was (T08-197).
#[derive(Clone, Copy, Debug)]
pub(crate) struct StandsOn {
    collider: ColliderId,
    feet: Vec3,
    on: On,
}

#[derive(Clone, Copy, Debug)]
enum On {
    Part(Riding),
    Door(super::DoorRiding),
}

impl StandsOn {
    /// Its collider.
    pub(crate) const fn collider(&self) -> ColliderId {
        self.collider
    }
}

/// A body standing on a mover's part (T07-061): which part, and where that part was when the body
/// last stood on it. The part's motion since then is what carries the body.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Riding {
    /// The detached placement ([`GameplayWorld::mover_part_matrix`]'s index).
    pub part: usize,
    /// The part's model-to-world matrix then.
    at: Mat4,
}

impl Riding {
    /// Where the point `p` that stood on the part has been carried to by a part now at `now`.
    fn carry(&self, now: Mat4, p: Vec3) -> Vec3 {
        (now * self.at.inverse()).transform_point3(p)
    }
}

/// A carried entity and where it stood when the level was spawned.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
struct Carried {
    entity: EntityId,
    /// The inverse of its rest world placement.
    rest_inverse: Mat4,
}

/// One detached placement (module docs).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct MoverPart {
    /// The static model entity this placement is, when the level has one with its serial: a script
    /// can hide it (`Disappear`, `crate::entities::macro_hidden_serials`).
    entity: Option<EntityId>,
    /// The entity that carries it, `None` when the level has no entity with its serial (it then stays
    /// where it was baked).
    carried: Option<Carried>,
    /// The matrix the placement was baked with.
    baked: Mat4,
    /// The boxes that stand for its collision mesh in the model's own space; empty when it does not
    /// collide (shared by every placement of a model).
    pub(super) boxes: Arc<[Aabb]>,
    /// Its model's file.
    pub(super) model: String,
    /// The skeleton and clips of a skinned placement, and the hulls a clip moves (module
    /// `anim_hulls`), which it then collides with instead of [`Self::boxes`].
    pub(super) rig: Option<Arc<super::anim_hulls::Rig>>,
    pub(super) hulls: Option<Arc<super::anim_hulls::BoneHulls>>,
    /// Which destruction phase of its entity it is (T09-163): there only while the entity is at
    /// that one. 0 is the model the level places.
    phase: usize,
}

/// What [`GameplayWorld`] keeps for the placements movers carry.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct MoverParts {
    /// The configured clip of the static models whose hulls start in one (T09-275,
    /// `anim_hulls`).
    pub(super) posed: std::collections::BTreeMap<EntityId, String>,
    /// Every carried static model entity by serial, from the level's records.
    carried: std::collections::BTreeMap<u32, Carried>,
    /// The detached placements, in the order [`GameplayWorld::register_mover_parts`] got them: the
    /// scene's static ones, then its animated ones.
    pub(super) parts: Vec<MoverPart>,
    /// The trigger areas the level's data parents to a mover (directly or through other parents): they
    /// move with it (T09-641, [`GameplayWorld::carry_trigger_areas`]).
    pub(super) areas: Vec<EntityId>,
    /// What the boxes of [`Self::parts`] are known by to a collision world that keeps those of the parts that stand
    /// still ([`GameplayWorld::place_colliders`]).
    #[serde(skip)]
    roster: Roster,
}

impl MoverParts {
    /// Say which phase of `entity`'s destruction chain (`models`, in order) each of its
    /// placements is.
    pub(super) fn set_phases<'a>(
        &mut self,
        entity: EntityId,
        models: impl Iterator<Item = &'a str> + Clone,
    ) {
        for part in self.parts.iter_mut().filter(|p| p.entity == Some(entity)) {
            let phase = models
                .clone()
                .position(|m| m.eq_ignore_ascii_case(&part.model));
            part.phase = phase.unwrap_or(0);
        }
    }
}

/// A rigid placement as a matrix.
pub(super) fn matrix_of(t: &Transform) -> Mat4 {
    let rotation = Quat::from_array(t.rotation);
    let rotation = if rotation.is_finite() && rotation.length_squared() > 1e-12 {
        rotation.normalize()
    } else {
        Quat::IDENTITY
    };
    Mat4::from_rotation_translation(rotation, Vec3::from_array(t.translation))
}

/// What the boxes of a placement are known by: whether it is animated, its model and, for one with hulls of its own,
/// which shares its boxes with no other of its model, its entity.
type PartKey = (bool, u32, u32);

fn part_key(scene: &LevelScene, animated: bool, model: u32, entity: Option<u32>) -> PartKey {
    let own = entity.filter(|_| scene.own_hull(entity, animated, model).is_some());
    (animated, model, own.unwrap_or(u32::MAX))
}

/// The boxes the placements a scene set apart collide with.
struct PartBoxes {
    /// Which of `made` a placement has; none when it does not collide.
    of: BTreeMap<PartKey, Option<usize>>,
    made: Vec<Arc<[Aabb]>>,
}

impl PartBoxes {
    /// One decomposition per shape, however many placements and models have it (T02-048: every tree of a level that can
    /// break brings a copy of the model it turns into), on the threads of the load if it is one.
    fn of(scene: &LevelScene) -> Self {
        let fixed = scene.movable.instances.iter().map(|inst| {
            let model = scene.models.get(inst.model as usize);
            let collision = scene.static_collision(inst).filter(|_| inst.collidable);
            let key = part_key(scene, false, inst.model, inst.entity);
            (key, model.map(|m| m.name.as_str()), collision)
        });
        let animated = scene.movable.skinned_instances.iter().map(|inst| {
            let model = scene.skinned_models.get(inst.model as usize);
            let collision = scene.animated_collision(inst).filter(|_| inst.collidable);
            let key = part_key(scene, true, inst.model, inst.entity);
            (key, model.map(|m| m.name.as_str()), collision)
        });
        let mut shapes: Vec<(&str, &CollisionData)> = Vec::new();
        let mut of = BTreeMap::new();
        for (key, name, collision) in fixed.chain(animated) {
            of.entry(key).or_insert_with(|| {
                let shape = (name.unwrap_or_default(), collision?);
                let known = shapes.iter().position(|known| *known == shape);
                Some(known.unwrap_or_else(|| {
                    shapes.push(shape);
                    shapes.len() - 1
                }))
            });
        }
        let mut made = Vec::with_capacity(shapes.len());
        let decompose = |(_, collision): &(&str, &CollisionData)| {
            solid_boxes(collision, BOX_GRID_CELLS, BOXES_PER_PART as usize).into()
        };
        in_order(&shapes, KEPT, decompose, |_, boxes| made.push(boxes));
        Self { of, made }
    }

    fn get(&self, key: PartKey) -> Arc<[Aabb]> {
        let made = self.of.get(&key).copied().flatten();
        made.and_then(|n| self.made.get(n).cloned())
            .unwrap_or_default()
    }
}

impl GameplayWorld {
    /// T09-641: a detector area the data parents to a mover goes where the mover carries it, as
    /// the static models do (the bird platform of the last arena of `5_6_skyislands` flies up out
    /// of the abyss to the arena and its detector, one of its children, is what takes the player
    /// off: it stayed 60 m below, where the platform began). Called every tick before the areas are tested.
    pub(super) fn carry_trigger_areas(&mut self) {
        for index in 0..self.mover_parts.areas.len() {
            let id = self.mover_parts.areas[index];
            let Ok(live) = self.model.world_transform(id) else {
                continue;
            };
            let at = Vec3::from_array(live.translation);
            let turn = Quat::from_array(live.rotation);
            if at.is_finite() && turn.is_finite() && turn.length_squared() > 1e-12 {
                self.triggers.place_area(id, at, turn.normalize());
            }
        }
    }

    /// Record which spawned static model entities a mover carries and where each one stands now (their
    /// rest placement; module docs). Called at the end of [`Self::spawn_records`].
    pub(super) fn collect_mover_children(&mut self, records: &[Record], report: &SpawnReport) {
        self.mover_parts.carried.clear();
        for (index, serial) in carried_static_models(records) {
            let Some(&(_, Some(entity))) = report.entities.get(index) else {
                continue;
            };
            let Ok(rest) = self.model.world_transform(entity) else {
                continue;
            };
            self.mover_parts.carried.insert(
                serial,
                Carried {
                    entity,
                    rest_inverse: matrix_of(&rest).inverse(),
                },
            );
        }
    }

    /// Take over the placements `scene` has detached ([`LevelScene::movable`]): from now on they follow
    /// their mover ([`Self::mover_part_matrix`]) and the ones with collision are moving colliders
    /// ([`Self::colliders`]). Call it after [`Self::spawn_level`]; a second call replaces the first.
    pub fn register_mover_parts(&mut self, scene: &LevelScene) {
        let mut parts = Vec::with_capacity(scene.movable.len());
        let boxes = PartBoxes::of(scene);
        let mut rigs: BTreeMap<u32, Arc<super::anim_hulls::Rig>> = BTreeMap::new();
        let mut part =
            |entity: Option<u32>, baked: Mat4, boxes: Arc<[Aabb]>, model: String, rig| {
                let carried = entity
                    .and_then(|s| self.mover_parts.carried.get(&s))
                    .copied();
                parts.push(MoverPart {
                    entity: entity
                        .and_then(|s| self.flow.static_serial.get(&s))
                        .copied(),
                    carried,
                    baked,
                    boxes,
                    model,
                    phase: 0,
                    rig,
                    hulls: None,
                });
            };
        for inst in &scene.movable.instances {
            let boxes = boxes.get(part_key(scene, false, inst.model, inst.entity));
            let model = scene.models.get(inst.model as usize);
            let name = model.map(|m| m.name.clone()).unwrap_or_default();
            part(inst.entity, inst.transform.matrix(), boxes, name, None);
        }
        for inst in &scene.movable.skinned_instances {
            let boxes = boxes.get(part_key(scene, true, inst.model, inst.entity));
            let model = scene.skinned_models.get(inst.model as usize);
            let name = model.map(|m| m.name.clone()).unwrap_or_default();
            let rig = model.map(|m| {
                Arc::clone(rigs.entry(inst.model).or_insert_with(|| {
                    Arc::new(super::anim_hulls::Rig {
                        skeleton: m.skeleton.clone(),
                        animations: m.animations.clone(),
                    })
                }))
            });
            part(inst.entity, inst.transform.matrix(), boxes, name, rig);
        }
        self.mover_parts.parts = parts;
        self.mover_parts.roster = Roster::default();
    }

    /// Start every mover's animation looping and run the mechanisms for `seconds` in steps of at most a
    /// thirtieth of a second (a diagnostic, `ss2-app --level NAME --screenshot OUT --at S`: it shows where a
    /// level's lifts are some time into their motion; nothing in play calls it).
    pub fn play_all_movers(&mut self, seconds: f32) {
        let ids: Vec<EntityId> = self.movers().map(|(id, _)| id).collect();
        for id in ids {
            let len = self.mover_anim_len(id);
            self.mover_play_loop(id, len);
        }
        let mut left = seconds.max(0.0);
        while left > 0.0 {
            let dt = left.min(1.0 / 30.0);
            self.think_mechanisms(dt);
            left -= dt;
        }
    }

    /// How many detached placements [`Self::register_mover_parts`] took over.
    #[must_use]
    pub fn mover_part_count(&self) -> usize {
        self.mover_parts.parts.len()
    }

    /// How many of them have an entity that carries them (the rest never move).
    #[must_use]
    pub fn mover_parts_carried(&self) -> usize {
        self.mover_parts
            .parts
            .iter()
            .filter(|p| p.carried.is_some())
            .count()
    }

    /// How many static model entities of the level a mover carries (a count of the data, whether or not
    /// the scene detached their placements).
    #[must_use]
    pub fn mover_carried_entities(&self) -> usize {
        self.mover_parts.carried.len()
    }

    /// The model-to-world matrix of detached placement `index` (the scene's static ones in order, then its
    /// animated ones) right now: the matrix it was baked with, moved by however far its mover has carried
    /// it. Falls back to the baked matrix for a placement nothing carries, and to the identity for an index
    /// out of range.
    #[must_use]
    pub fn mover_part_matrix(&self, index: usize) -> Mat4 {
        let Some(part) = self.mover_parts.parts.get(index) else {
            return Mat4::IDENTITY;
        };
        // A script made it disappear: it collapses to a point (nothing is drawn of it).
        if self.mover_part_gone(part) {
            return Mat4::from_scale(Vec3::ZERO);
        }
        let Some(carried) = part.carried else {
            return part.baked;
        };
        match self.model.world_transform(carried.entity) {
            Ok(live) => matrix_of(&live) * carried.rest_inverse * part.baked,
            Err(_) => part.baked,
        }
    }

    /// What became of the static model of `serial` for what hangs on it (a flare, T06-068): the motion its mover
    /// has given it since it was placed, or `None` while it is broken or made to disappear, when what hangs on it
    /// is not there either. One the level does not know has not moved.
    #[must_use]
    pub fn hung_on_static(&self, serial: u32) -> Option<Mat4> {
        let Some(&entity) = self.flow.static_serial.get(&serial) else {
            return Some(Mat4::IDENTITY);
        };
        self.static_model_motion(entity)
    }

    /// [`Self::hung_on_static`] for the static model entity `entity`: the motion its mover has given it since it was
    /// placed, or `None` while it is broken or made to disappear.
    #[must_use]
    pub fn static_model_motion(&self, entity: EntityId) -> Option<Mat4> {
        // The original hides it as the model breaks (any phase: the model's children go) or is shut down.
        if self.flow.hidden.contains(&entity) || self.static_phase(entity) != 0 {
            return None;
        }
        let carried = self
            .mover_parts
            .parts
            .iter()
            .position(|p| p.entity == Some(entity) && p.carried.is_some());
        Some(carried.map_or(Mat4::IDENTITY, |i| {
            self.mover_part_matrix(i) * self.mover_parts.parts[i].baked.inverse()
        }))
    }

    /// Where a body that stood at `p` on a part ([`Riding`]) is now that the part has moved, and the
    /// riding to keep for the next tick (T07-061). `None` when the part is gone (it no longer carries
    /// anything).
    pub(crate) fn carry_rider(&self, riding: Riding, p: Vec3) -> Option<(Vec3, Riding)> {
        let part = self.mover_parts.parts.get(riding.part)?;
        if self.mover_part_gone(part) {
            return None;
        }
        let now = self.mover_part_matrix(riding.part);
        let to = riding.carry(now, p);
        to.is_finite().then_some((
            to,
            Riding {
                part: riding.part,
                at: now,
            },
        ))
    }

    /// For tools (T07-100): the mover whose motion detached placement `index` goes with (the nearest of its parents that is
    /// one), `None` for a placement nothing carries.
    #[must_use]
    pub fn mover_of_part(&self, index: usize) -> Option<EntityId> {
        let mut at = self.mover_parts.parts.get(index)?.carried?.entity;
        for _ in 0..64 {
            at = self.model.parent_of(at).ok()??;
            if self.movers.contains_key(&at) {
                return Some(at);
            }
        }
        None
    }

    /// For tools (T07-100): the entity and the model file of detached placement `index`, and whether the hulls of its model
    /// move with its clips (`anim_hulls`).
    #[must_use]
    pub fn mover_part_about(&self, index: usize) -> Option<(Option<EntityId>, &str, bool)> {
        let part = self.mover_parts.parts.get(index)?;
        Some((part.entity, part.model.as_str(), part.hulls.is_some()))
    }

    /// For tools (T07-100): where the mover `id` stands now, and where `seconds` into its clip `clip` it would stand.
    #[must_use]
    pub fn mover_placed(&self, id: EntityId, at: Option<(usize, f32)>) -> Option<Mat4> {
        let now = matrix_of(&self.model.world_transform(id).ok()?);
        let Some((clip, seconds)) = at else {
            return Some(now);
        };
        let env = self.mover_envelopes.get(&id)?;
        let anim = env.clips.get(clip)?;
        let local =
            crate::mechanisms::sample_mover_placement(seconds, false, anim, env.default_local);
        let parent = match self.model.parent_of(id).ok()? {
            Some(parent) => matrix_of(&self.model.world_transform(parent).ok()?),
            None => Mat4::IDENTITY,
        };
        Some(parent * matrix_of(&local))
    }

    /// For tools (T07-100): the clips of the mover `id`, by the names scripts call them.
    #[must_use]
    pub fn mover_clips(&self, id: EntityId) -> &[ss2_format_ans::Animation] {
        self.mover_envelopes
            .get(&id)
            .map_or(&[], |e| e.clips.as_slice())
    }

    /// The models of the movers' parts, in the parts' order.
    pub(super) fn mover_part_models(&self) -> impl Iterator<Item = &str> {
        self.mover_parts.parts.iter().map(|p| p.model.as_str())
    }

    /// The model file of the mover part whose box `collider` is.
    pub(super) fn mover_part_model(&self, collider: ColliderId) -> Option<&str> {
        let part = mover_part_of_collider(collider)?;
        self.mover_parts.parts.get(part).map(|p| p.model.as_str())
    }

    /// The riding of a body that stands on the moving collider `ground` (T07-056): `Some` when it is
    /// one of a mover's parts, `None` for a door, a prop or any other collider (and for no collider).
    #[must_use]
    pub(crate) fn rider_on(&self, ground: Option<ColliderId>) -> Option<Riding> {
        self.ride(self.part_of(ground?)?)
    }

    /// The part whose box `collider` is. The boxes of a part that breaks or tells of hits carry
    /// its entity's collider instead of a part's (`push_part_boxes`).
    pub fn part_of(&self, collider: ColliderId) -> Option<usize> {
        mover_part_of_collider(collider).or_else(|| {
            self.mover_parts.parts.iter().position(|part| {
                !self.mover_part_gone(part)
                    && part.entity.and_then(|e| self.static_collider(e)) == Some(collider)
            })
        })
    }

    /// The parts whose boxes carry their entity's collider, by that id, for the floor probe
    /// ([`crate::ground::GroundEnv::owned`], T09-855).
    pub(crate) fn owned_part_ids(&self) -> Vec<(u64, usize)> {
        let mut ids: Vec<(u64, usize)> = self
            .mover_parts
            .parts
            .iter()
            .enumerate()
            .filter(|(_, part)| !self.mover_part_gone(part))
            .filter_map(|(index, part)| Some((self.static_collider(part.entity?)?.0, index)))
            .collect();
        ids.sort_unstable();
        ids
    }

    /// The part of `riding` where it is now (T07-100).
    pub(crate) fn ride_again(&self, riding: Riding) -> Option<Riding> {
        self.ride(riding.part)
    }

    /// A body now stands on part `part` (T07-061): remember where the part is.
    pub(super) fn ride(&self, part: usize) -> Option<Riding> {
        (part < self.mover_parts.parts.len()).then(|| Riding {
            part,
            at: self.mover_part_matrix(part),
        })
    }

    /// T07-061: every puppet that stood on a mover's part at the end of the last AI tick is carried
    /// by that part's motion since, until it walks or falls off on its own (a stand-in for the
    /// original's solver carrying a body on a moving support). Its heading is kept (a turning
    /// platform moves it round, it does not turn it: labelled simplification).
    pub(super) fn carry_puppet_riders(&mut self) {
        if !self.has_mover_parts() {
            return;
        }
        let riders: Vec<(EntityId, Option<(Vec3, Riding)>)> = self
            .puppets
            .values()
            .filter_map(|p| {
                let riding = p.riding?;
                let stands =
                    p.present() && p.walks_on_ground() && p.ground.platform() == Some(riding.part);
                Some((
                    p.entity,
                    stands.then(|| self.carry_rider(riding, p.position))?,
                ))
            })
            .collect();
        for (id, carried) in riders {
            let Some(puppet) = self.puppets.get_mut(&id) else {
                continue;
            };
            let Some((to, riding)) = carried else {
                // T09-855: what it stood on is gone, so it looks for its floor, walking or not.
                puppet.riding = None;
                puppet.ground.unsettle();
                continue;
            };
            puppet.riding = Some(riding);
            super::place_puppet(&mut self.model, puppet, to, 0.0);
            puppet.ground.carried_to(puppet.position);
        }
    }

    /// T07-061: which mover's part each puppet stands on now, for the next tick's
    /// [`Self::carry_puppet_riders`].
    pub(super) fn note_puppet_riders(&mut self) {
        if !self.has_mover_parts() {
            return;
        }
        let standing: Vec<(EntityId, Option<Riding>)> = self
            .puppets
            .values()
            .map(|p| {
                let part = p
                    .ground
                    .platform()
                    .filter(|_| p.present() && p.walks_on_ground());
                (p.entity, part.and_then(|part| self.ride(part)))
            })
            .collect();
        for (id, riding) in standing {
            if let Some(puppet) = self.puppets.get_mut(&id) {
                puppet.riding = riding;
            }
        }
    }

    /// T08-197: the puppets that stand on a mover's part or a door's hull now.
    pub(crate) fn standing_on_movers(&self) -> Vec<StandsOn> {
        if !self.has_mover_parts() && self.doors.is_empty() {
            return Vec::new();
        }
        let walking = (self.puppets.values()).filter(|p| p.present() && p.walks_on_ground());
        walking
            .filter_map(|p| {
                let on = match (p.ground.platform(), p.ground.door()) {
                    (Some(part), _) => On::Part(self.ride(part)?),
                    (None, door) => {
                        On::Door(self.door_rider_on(Some(ColliderId(door?)), p.position)?)
                    }
                };
                Some(StandsOn {
                    collider: p.collider_id,
                    feet: p.position,
                    on,
                })
            })
            .collect()
    }

    /// How far what `body` stood on has carried it since; zero when that is gone.
    pub(crate) fn carried_since(&self, body: &StandsOn) -> Vec3 {
        let to = match body.on {
            On::Part(riding) => self.carry_rider(riding, body.feet).map(|(to, _)| to),
            On::Door(riding) => self.carry_door_rider(riding, body.feet).map(|(to, _)| to),
        };
        to.map_or(Vec3::ZERO, |to| to - body.feet)
    }

    /// T09-132: whether a door or a mover's part can come down on a puppet that stands still.
    pub(super) fn has_closing_colliders(&self) -> bool {
        self.has_mover_parts() || (self.door_collision && !self.doors.is_empty())
    }

    /// Whether any placement is carried by a mover: nothing can ride without one.
    pub(super) fn has_mover_parts(&self) -> bool {
        !self.mover_parts.parts.is_empty()
    }

    /// Whether a part is not there now: its entity has disappeared, or it is another phase of
    /// its destruction than the one the entity is at.
    fn mover_part_gone(&self, part: &MoverPart) -> bool {
        part.entity.map_or(part.phase != 0, |e| {
            self.flow.hidden.contains(&e) || self.static_phase(e) != part.phase
        })
    }

    /// How many boxes the detached placements have, those that are gone included.
    pub(super) fn mover_part_boxes(&self) -> usize {
        self.mover_parts.parts.iter().map(|p| p.boxes.len()).sum()
    }

    /// The detached placements that collide now, and the collider the boxes of each are hit as when that is the entity
    /// itself: scenery that breaks or tells of a hit (T09-163, T09-261).
    fn solid_parts(&self) -> impl Iterator<Item = (usize, &MoverPart, Option<ColliderId>)> {
        (self.mover_parts.parts.iter().enumerate())
            .filter(|(_, part)| !part.boxes.is_empty() && !self.mover_part_gone(part))
            .map(|(i, part)| (i, part, part.entity.and_then(|e| self.static_collider(e))))
    }

    /// Add the hulls of the detached placements that collide with those a clip moves to `all`, for
    /// [`Self::colliders`] (T09-277: a door's, where the clip a script plays on it has them).
    pub(super) fn push_posed_part_colliders(&self, all: &mut Vec<DynamicCollider>) {
        for (index, part, id) in self.solid_parts() {
            let Some(hulls) = &part.hulls else {
                continue;
            };
            let clip = part.entity.and_then(|e| self.part_clip(e));
            let placed = hulls.colliders(self.mover_part_matrix(index), clip, first_box(index));
            all.extend(placed.into_iter().map(|collider| DynamicCollider {
                id: id.unwrap_or(collider.id),
                ..collider
            }));
        }
    }

    /// The other detached placements that collide, each at its live placement: what
    /// [`Self::push_part_boxes`] places its boxes by.
    pub(crate) fn part_assemblies(&self) -> impl Iterator<Item = AssemblyKey> {
        self.solid_parts()
            .filter(|(_, part, _)| part.hulls.is_none())
            .map(|(index, _, id)| AssemblyKey {
                index: index as u32,
                id,
                at: self.mover_part_matrix(index),
            })
    }

    /// The roster of [`Self::part_assemblies`].
    pub(super) fn part_roster(&self) -> &Roster {
        &self.mover_parts.roster
    }

    /// Add the boxes of the detached placement of `key` to `all` (module docs, the labelled simplification). They
    /// follow from the key and from what [`Self::register_mover_parts`] was given, and from nothing else: a collision
    /// world keeps them for as long as both stay the same.
    pub(super) fn push_part_boxes(&self, key: &AssemblyKey, all: &mut Vec<DynamicCollider>) {
        let index = key.index as usize;
        let turn = turn_of(key.at);
        let boxes = self.mover_parts.parts[index].boxes.iter().enumerate();
        all.extend(boxes.map(|(b, local)| {
            let (shape, position) = placed_box(local, key.at, turn);
            DynamicCollider {
                id: key.id.unwrap_or(ColliderId(first_box(index) + b as u64)),
                layers: Layers::PLATFORM,
                shape,
                position,
                material: PhysMaterialId::default(),
            }
        }));
    }
}

/// The collider id of the first box of detached placement `index`, when its boxes are not hit as its entity.
const fn first_box(index: usize) -> u64 {
    PART_COLLIDER_BASE + index as u64 * BOXES_PER_PART
}

/// The scale and the rotation of a part that stands askew. `None` for one whose boxes stay boxes along
/// the world's axes, and for a sheared matrix, which has no turned box.
fn turn_of(matrix: Mat4) -> Option<(Vec3, Quat)> {
    let (scale, rotation, at) = matrix.to_scale_rotation_translation();
    let askew = [Vec3::X, Vec3::Y, Vec3::Z]
        .iter()
        .any(|&a| (rotation * a).abs().max_element() < ALIGNED);
    let exact = || {
        Mat4::from_scale_rotation_translation(scale, rotation, at)
            .abs_diff_eq(matrix, 1e-3 * scale.abs().max_element().max(1.0))
    };
    (askew && exact()).then(|| (scale.abs(), rotation.normalize()))
}

/// The collider of a model's box `local` at `matrix`: its shape and its centre. A box that is flat
/// upwards is a floor: it gets its thickness below it, so what is stood on stays where the mesh puts it.
fn placed_box(local: &Aabb, matrix: Mat4, turn: Option<(Vec3, Quat)>) -> (Shape, Vec3) {
    let Some((scale, rotation)) = turn else {
        let mut world = local.transformed(matrix);
        world.min.y = world.min.y.min(world.max.y - 2.0 * MIN_HALF_EXTENT);
        let half_extents =
            world
                .half_extents()
                .max(Vec3::new(MIN_HALF_EXTENT, 0.0, MIN_HALF_EXTENT));
        return (Shape::Box { half_extents }, world.center());
    };
    let thin = local.half_extents() * scale;
    let half_extents = thin.max(Vec3::splat(MIN_HALF_EXTENT));
    let axes = [Vec3::X, Vec3::Y, Vec3::Z].map(|a| rotation * a);
    let up = (0..3).fold(0, |best, i| {
        if axes[i].y.abs() > axes[best].y.abs() {
            i
        } else {
            best
        }
    });
    let sink = axes[up] * axes[up].y.signum() * (half_extents[up] - thin[up]);
    (
        Shape::TurnedBox {
            half_extents,
            rotation,
        },
        matrix.transform_point3(local.center()) - sink,
    )
}

#[cfg(test)]
#[path = "entities_mover_parts_tests.rs"]
mod tests;
