//! Barrier fields and force fields (roadmap T09-081): the invisible walls scripts switch on and off.
//!
//! Derived from `Sam2Game.dll`'s `CBarrierFieldEntity`/`CBarrierFieldProperties` (the data class
//! `SBarrierFieldEntity`), checked against `docs/re/mechanism-classes-movers.md` section 7:
//!
//! * A barrier field is a **model hull**: the collision mesh of an embedded model
//!   (`ep_pmcModel`, 822 of the 825 placed ones are stored inside the world), scaled by
//!   `ep_vStretch`, standing at the entity's own placement. There is nothing to draw (its only
//!   renderables are editor ones). When the entity has a parent (an animated mover in 48 cases,
//!   a static model in 110) the hull follows the parent's body; here it follows the entity's own
//!   live placement, which the entity model already moves with its parent.
//! * `Enable` runs the shared state function that sets up the default collision: the hull's
//!   category becomes `barrier`, or `custom_barrier` when `en_bCustom`, and `en_bEnabled` is 1.
//!   `Disable` runs the same function for the other state: the category becomes `ignoreall` and
//!   `en_bEnabled` is 0. Both are plain function calls: no effect, no waiting, no event. A field
//!   starts enabled (`OnCreate` sets up the collision; all 825 records store 1).
//! * Which character a field stops is the original's own **category table** (T09-346; read from
//!   the game module's start-up routine, `docs/re/wld-physics.md`): a field is a hull of
//!   category `barrier`, or `custom_barrier`, whose default is "not tested", and only the pairs
//!   set for it are: `barrier` with `character` (and with `player` and
//!   `character_blocked_by_custom_barrier`, which started as copies of `character` after that
//!   pair was set), `custom_barrier` with `character_blocked_by_custom_barrier` only.
//!   `character_through_barrier` was copied before the `barrier` pair was set and so has none.
//!   A puppet's category follows its `en_bcBarrierCollision` (0 `character`, 1
//!   `character_through_barrier`, 2 `character_blocked_by_custom_barrier`), whatever the field's
//!   state; the player's is `player`. [`PAIRS`] is that table; a disabled field's category
//!   (`ignoreall`) pairs with nothing. A corpse (`corpse`, set up with `barrier` both ways) is
//!   stopped by a plain field, whoever it was (T09-381); props, items, debris and shots have no
//!   pair with either kind and pass (T09-251).
//! * A face of the hull touches a body only while the **middle of the body is in front** of the
//!   face's plane (the side its winding faces), whichever way the body moves; a face whose
//!   collision surface is double-sided turns towards the body. This is how the engine collides
//!   any primitive hull with any model hull (read from `Engine.dll`), not a rule of barriers. It
//!   is what lets the enemies of `1_3_village` walk up the ramps outside the fence field, whose
//!   sides face into the ramp, cross the fence, which faces inwards, and not come back.
//! * A character takes its floor from any contact that pushes it up, so a sloped field is a
//!   floor to those it stops.
//! * Shots and projectiles are not stopped: nothing in this module touches the physics world the
//!   weapons cast against.
//! * `CForceFieldEntity` has no code in the shipped game module (its class is engine-side; only
//!   the force-field hull is exported), so `Enable`/`Disable` of a force field is the state flag
//!   `en_bEnabled` only (38 placed, 9 script uses). What a field does to what is inside it is
//!   [`crate::force_fields`] (T09-346), run against the player by
//!   [`GameplayWorld::step_force_fields`].
//!
//! ## What this engine does with a barrier
//!
//! For the walking player (on foot or driving a ride's body) the enabled fields are part of the
//! world its walker collides with ([`BarrierSet::around`], used by [`crate::play::PlaySession`]):
//! walls, floors and steps alike. The AI-moved puppets are kept out by [`BarrierSet::constrain`]
//! (a capsule sweep against the hull's triangles, then a slide along the wall) and stand on a
//! sloped field by [`BarrierSet::floor_under`], both from `GameplayWorld::think_ai`. To one that
//! walks a face it can stand on is the floor alone, as the level's are ([`Body::on_feet`], T09-870):
//! the round side of a wide body meets the ramp or the roof ahead of its feet and would be held by
//! it (the big spider of `7_6_city_part_iii`, 24.7 m in radius, on the ramp behind a house). A disabled
//! field is simply not in the set.
//! The three barrier models stored in an external `.mdl` are read through the file system by
//! [`GameplayWorld::resolve_barrier_models`] (T09-093) and block like the embedded ones.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ss2_core::math::{Mat4, Vec3};
use ss2_physics::geometry::{Ray, SweepHit};
use ss2_physics::query::{Hit, Overlap, QueryError, QueryFilter, Shape, SpatialQuery};
use ss2_physics::spatial::Triangle;
use ss2_sim::{EntityId, Record, RecordValue, SpawnReport};
use ss2_vfs::Vfs;

use super::GameplayWorld;
use super::mover_parts::matrix_of;
use crate::macros::ActionOutcome;

/// How far a body is kept from the wall it slid along.
const SKIN: f32 = 0.002;
/// Wall contacts one move may slide along before it gives up the rest of the step.
const MAX_SLIDES: usize = 4;

/// `BarrierCollision`: how a character reacts to barrier fields (`puppet-classes.md`, `BC_`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BarrierCollision {
    /// 0 `BC_BLOCKED_BY_BARRIER`: the default.
    #[default]
    BlockedByBarrier,
    /// 1 `BC_PASS_THROUGH_BARRIER`.
    PassThroughBarrier,
    /// 2 `BC_BLOCKED_BY_CUSTOM_BARRIER`.
    BlockedByCustomBarrier,
}

impl BarrierCollision {
    /// The mode stored in a record (anything unknown is the default).
    #[must_use]
    pub fn from_raw(raw: i64) -> Self {
        match raw {
            1 => Self::PassThroughBarrier,
            2 => Self::BlockedByCustomBarrier,
            _ => Self::BlockedByBarrier,
        }
    }

    /// The collision category a character in this mode puts its hull in
    /// (`CPuppetEntity::GetCollisionCategory`).
    #[must_use]
    pub fn category(self) -> HullCategory {
        match self {
            Self::BlockedByBarrier => HullCategory::Character,
            Self::PassThroughBarrier => HullCategory::CharacterThroughBarrier,
            Self::BlockedByCustomBarrier => HullCategory::CharacterBlockedByCustomBarrier,
        }
    }
}

/// The collision categories of the game's characters that matter to the barrier fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HullCategory {
    /// `character`: every legged puppet in mode 0.
    Character,
    /// `character_through_barrier`: a puppet in mode 1.
    CharacterThroughBarrier,
    /// `character_blocked_by_custom_barrier`: a puppet in mode 2.
    CharacterBlockedByCustomBarrier,
    /// `player`: the player's hull.
    Player,
    /// `corpse`: the body of a dead puppet.
    Corpse,
}

/// The category of a barrier field's hull, switched on (a switched-off field is `ignoreall`:
/// it pairs with nothing).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldCategory {
    /// `barrier`.
    Barrier,
    /// `custom_barrier` (`en_bCustom`).
    CustomBarrier,
}

/// The pairs the game's category table sets for a barrier field's category against a character's
/// (module docs): the field's default is "not tested", so a pair that is not here does not collide.
pub const PAIRS: [(FieldCategory, HullCategory); 5] = [
    (FieldCategory::Barrier, HullCategory::Character),
    (FieldCategory::Barrier, HullCategory::Player),
    (
        FieldCategory::Barrier,
        HullCategory::CharacterBlockedByCustomBarrier,
    ),
    (
        FieldCategory::CustomBarrier,
        HullCategory::CharacterBlockedByCustomBarrier,
    ),
    (FieldCategory::Barrier, HullCategory::Corpse),
];

impl HullCategory {
    /// Whether a field of category `field` is tested against a hull of this category.
    #[must_use]
    pub fn meets(self, field: FieldCategory) -> bool {
        PAIRS.contains(&(field, self))
    }
}

/// Who is being moved: the barrier mode decides which fields stop it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mover {
    /// A player: category `player`.
    Player,
    /// A puppet with its own mode.
    Puppet(BarrierCollision),
    /// The body of a dead puppet, whatever its mode was.
    Corpse,
}

impl Mover {
    /// The category of its hull.
    #[must_use]
    pub fn category(self) -> HullCategory {
        match self {
            Self::Player => HullCategory::Player,
            Self::Puppet(mode) => mode.category(),
            Self::Corpse => HullCategory::Corpse,
        }
    }

    fn blocked_by(self, custom: bool) -> bool {
        let field = if custom {
            FieldCategory::CustomBarrier
        } else {
            FieldCategory::Barrier
        };
        self.category().meets(field)
    }
}

/// The body that is kept out of the fields: a capsule standing along +Y.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    /// Who it is.
    pub who: Mover,
    /// The capsule's radius.
    pub radius: f32,
    /// Height of the lower end of the capsule's axis above the position that is moved.
    pub bottom: f32,
    /// Height of the upper end of the capsule's axis above the position that is moved.
    pub top: f32,
    /// It walks up what is no steeper than the walkable slope ([`BarrierSet::floor_under`]): such a
    /// face is its floor and not a wall (T09-870).
    pub on_feet: bool,
}

impl Body {
    /// This body as one that walks ([`Body::on_feet`]).
    #[must_use]
    pub fn walking(self) -> Self {
        Self {
            on_feet: true,
            ..self
        }
    }

    /// A player walking with `radius` and `height` above the feet.
    #[must_use]
    pub fn walker(radius: f32, height: f32) -> Self {
        let top = (height - radius).max(radius);
        Self {
            who: Mover::Player,
            radius,
            bottom: radius,
            top,
            on_feet: false,
        }
    }

    /// A walking puppet with its own hull's `radius` and `height` (T09-130, [`crate::hull`]).
    #[must_use]
    pub fn puppet_sized(mode: BarrierCollision, radius: f32, height: f32) -> Self {
        let radius = radius.max(0.05);
        Self {
            who: Mover::Puppet(mode),
            radius,
            bottom: radius,
            top: (height - radius).max(radius),
            on_feet: false,
        }
    }

    /// A puppet that is not a walker (**provisional** size: a 0.5 m radius capsule 1.5 m tall).
    #[must_use]
    pub fn puppet(mode: BarrierCollision) -> Self {
        Self {
            who: Mover::Puppet(mode),
            radius: 0.5,
            bottom: 0.5,
            top: 1.0,
            on_feet: false,
        }
    }
}

/// Whether a character on its feet stands on `face`: it is no steeper than the walkable slope.
fn walkable(face: &Triangle) -> bool {
    let normal = (face.b - face.a).cross(face.c - face.a);
    normal.y >= crate::ground::CLIMBABLE_COS * normal.length()
}

/// One field of a [`BarrierSet`].
#[derive(Clone, Debug)]
struct Active {
    custom: bool,
    triangles: Arc<[[Vec3; 3]]>,
    matrix: Mat4,
    lo: Vec3,
    hi: Vec3,
}

impl Active {
    /// The faces that a body whose middle is at `middle` can touch, in world space.
    fn faces_towards(&self, middle: Vec3) -> impl Iterator<Item = Triangle> + '_ {
        self.triangles.iter().filter_map(move |t| {
            let [a, b, c] = t.map(|v| self.matrix.transform_point3(v));
            ((b - a).cross(c - a).dot(middle - a) > 0.0).then(|| Triangle::new(a, b, c))
        })
    }
}

/// The physical world with the enabled barrier fields that stop `who` ([`BarrierSet::around`]).
/// Sphere and capsule casts and rays meet the fields; the other queries are the world's alone.
pub struct Walled<'a, W: SpatialQuery + ?Sized = dyn SpatialQuery> {
    world: &'a W,
    fields: &'a BarrierSet,
    who: Mover,
}

impl<W: SpatialQuery + ?Sized> SpatialQuery for Walled<'_, W> {
    fn raycast(&self, ray: &Ray, max_distance: f32, filter: &QueryFilter) -> Option<Hit> {
        let mut best = self.world.raycast(ray, max_distance, filter);
        for field in self
            .fields
            .items
            .iter()
            .filter(|f| self.who.blocked_by(f.custom))
        {
            for triangle in field.faces_towards(ray.origin) {
                let limit = best.map_or(max_distance, |h| h.distance);
                if let Some(hit) = triangle.raycast(ray, limit) {
                    best = Some(Hit {
                        distance: hit.t,
                        point: hit.point,
                        normal: (triangle.b - triangle.a)
                            .cross(triangle.c - triangle.a)
                            .normalize_or_zero(),
                        material: Default::default(),
                        collider: None,
                        started_overlapping: false,
                        triangle: None,
                    });
                }
            }
        }
        best
    }

    fn raycast_all(&self, ray: &Ray, max_distance: f32, filter: &QueryFilter, out: &mut Vec<Hit>) {
        self.world.raycast_all(ray, max_distance, filter, out);
    }

    fn shapecast(
        &self,
        shape: &Shape,
        from: Vec3,
        delta: Vec3,
        filter: &QueryFilter,
    ) -> Result<Option<Hit>, QueryError> {
        let mut best = self.world.shapecast(shape, from, delta, filter)?;
        let (half, radius) = match *shape {
            Shape::Sphere { radius } => (0.0, radius),
            Shape::Capsule {
                half_height,
                radius,
            } => (half_height, radius),
            _ => return Ok(best),
        };
        let (a, b) = (from - Vec3::Y * half, from + Vec3::Y * half);
        let pad = Vec3::splat(radius + SKIN);
        let lo = a.min(a + delta) - pad;
        let hi = b.max(b + delta) + pad;
        let length = delta.length();
        for field in self
            .fields
            .items
            .iter()
            .filter(|f| self.who.blocked_by(f.custom))
        {
            if field.hi.cmplt(lo).any() || field.lo.cmpgt(hi).any() {
                continue;
            }
            for triangle in field.faces_towards(from) {
                let Some(hit) = triangle.sweep_capsule(a, b, radius, delta) else {
                    continue;
                };
                let distance = if hit.overlapping_at_start {
                    0.0
                } else {
                    hit.t * length
                };
                // The nearest wins; at the same distance, the one moved into.
                let nearer = best.is_none_or(|h| {
                    distance < h.distance
                        || (distance == h.distance && hit.normal.dot(delta) < h.normal.dot(delta))
                });
                if nearer {
                    let moved = delta * hit.t;
                    best = Some(Hit {
                        distance,
                        point: triangle.closest_points_segment(a + moved, b + moved).1,
                        normal: hit.normal,
                        material: Default::default(),
                        collider: None,
                        started_overlapping: hit.overlapping_at_start,
                        triangle: None,
                    });
                }
            }
        }
        Ok(best)
    }

    fn overlap(
        &self,
        shape: &Shape,
        at: Vec3,
        filter: &QueryFilter,
        out: &mut Vec<Overlap>,
    ) -> Result<(), QueryError> {
        self.world.overlap(shape, at, filter, out)
    }
}

/// The enabled barrier fields of a level at one moment, with where they stand now.
#[derive(Clone, Debug, Default)]
pub struct BarrierSet {
    items: Vec<Active>,
}

impl BarrierSet {
    /// Whether no field blocks anything.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// How many fields are in the set.
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Every face, in world space, of the fields whose box meets the box `lo`..`hi`, and whether the field is a custom
    /// barrier: what a tool draws or replays (T07-098).
    #[must_use]
    pub fn faces_near(&self, lo: Vec3, hi: Vec3) -> Vec<(bool, [Vec3; 3])> {
        let mut out = Vec::new();
        for field in &self.items {
            if field.hi.cmplt(lo).any() || field.lo.cmpgt(hi).any() {
                continue;
            }
            for t in field.triangles.iter() {
                out.push((field.custom, t.map(|v| field.matrix.transform_point3(v))));
            }
        }
        out
    }

    /// For each field: whether it is a custom one, how many faces it has and the corners of its box in the world.
    /// For tools that compare two worlds.
    #[must_use]
    pub fn outline(&self) -> Vec<(bool, usize, Vec3, Vec3)> {
        self.items
            .iter()
            .map(|f| (f.custom, f.triangles.len(), f.lo, f.hi))
            .collect()
    }

    /// The height of the highest walkable face, no higher than `ceiling`, that a field stopping
    /// `body` has under (or over) the point `at` seen from above: what such a body stands on
    /// when it has walked up a sloped field.
    #[must_use]
    pub fn floor_under(&self, at: Vec3, ceiling: f32, body: &Body) -> Option<f32> {
        let mut best: Option<f32> = None;
        for field in self.items.iter().filter(|f| body.who.blocked_by(f.custom)) {
            if at.x < field.lo.x || at.x > field.hi.x || at.z < field.lo.z || at.z > field.hi.z {
                continue;
            }
            for t in field.triangles.iter() {
                let [a, b, c] = t.map(|v| field.matrix.transform_point3(v));
                let normal = (b - a).cross(c - a).normalize_or_zero();
                if normal.y < crate::ground::CLIMBABLE_COS {
                    continue;
                }
                // Where `at` is within the triangle's outline on the ground plane.
                let area = (b.x - a.x) * (c.z - a.z) - (c.x - a.x) * (b.z - a.z);
                if area.abs() < 1e-9 {
                    continue;
                }
                let u = ((at.x - a.x) * (c.z - a.z) - (c.x - a.x) * (at.z - a.z)) / area;
                let v = ((b.x - a.x) * (at.z - a.z) - (at.x - a.x) * (b.z - a.z)) / area;
                if u < 0.0 || v < 0.0 || u + v > 1.0 {
                    continue;
                }
                let height = a.y + u * (b.y - a.y) + v * (c.y - a.y);
                if height <= ceiling && best.is_none_or(|h| height > h) {
                    best = Some(height);
                }
            }
        }
        best
    }

    /// `world` with the fields that stop `who` as part of it: what a walker collides with.
    #[must_use]
    pub fn around<'a, W: SpatialQuery + ?Sized>(
        &'a self,
        world: &'a W,
        who: Mover,
    ) -> Walled<'a, W> {
        Walled {
            world,
            fields: self,
            who,
        }
    }

    /// Move `body` from `from` towards `to` without going through a field that stops it: the
    /// move stops at the wall and its remainder slides along it (up to four
    /// contacts). A body that starts inside a field may leave it by moving away from the wall.
    /// Returns where it ends up (`to` when nothing is in the way).
    #[must_use]
    pub fn constrain(&self, from: Vec3, to: Vec3, body: &Body) -> Vec3 {
        if self.items.is_empty() || !from.is_finite() || !to.is_finite() {
            return to;
        }
        let blocking: Vec<&Active> = self
            .items
            .iter()
            .filter(|f| body.who.blocked_by(f.custom))
            .collect();
        if blocking.is_empty() {
            return to;
        }
        let low = Vec3::Y * body.bottom;
        let high = Vec3::Y * body.top;
        let middle = (low + high) * 0.5;
        let mut position = from;
        let mut rest = to - from;
        for _ in 0..MAX_SLIDES {
            if rest.length_squared() < 1e-12 {
                break;
            }
            let (a, b) = (position + low, position + high);
            let pad = Vec3::splat(body.radius + SKIN);
            let lo = a.min(b).min(a + rest).min(b + rest) - pad;
            let hi = a.max(b).max(a + rest).max(b + rest) + pad;
            let mut best: Option<SweepHit> = None;
            for field in &blocking {
                if field.hi.cmplt(lo).any() || field.lo.cmpgt(hi).any() {
                    continue;
                }
                for triangle in field.faces_towards(position + middle) {
                    if body.on_feet && walkable(&triangle) {
                        continue;
                    }
                    if let Some(hit) = triangle.sweep_capsule(a, b, body.radius, rest)
                        // A face the body is already in and is leaving does not stop it.
                        && !(hit.overlapping_at_start && rest.dot(hit.normal) >= 0.0)
                        && best.is_none_or(|current| hit.t < current.t)
                    {
                        best = Some(hit);
                    }
                }
            }
            let Some(hit) = best else {
                position += rest;
                break;
            };
            let normal = hit.normal;
            position += rest * hit.t + normal * SKIN;
            let left = rest * (1.0 - hit.t);
            rest = left - normal * left.dot(normal).min(0.0);
        }
        position
    }
}

/// One placed barrier field.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Field {
    /// `en_bEnabled`.
    enabled: bool,
    /// `en_bCustom`: the `custom_barrier` category.
    custom: bool,
    /// The collision mesh's triangles, scaled by the stretch, in the model's own space; empty
    /// when the field's model could not be read (it blocks nothing then).
    triangles: Arc<[[Vec3; 3]]>,
    /// The box around them.
    lo: Vec3,
    hi: Vec3,
    /// The object id of the field's model in the world file (`ep_pmcModel`).
    model: Option<u32>,
    stretch: Vec3,
    /// The path of the field's model when it is an external `.mdl` (3 placed fields), until
    /// [`GameplayWorld::resolve_barrier_models`] has read it.
    external: Option<String>,
}

impl Default for Field {
    fn default() -> Self {
        Self {
            enabled: true,
            custom: false,
            triangles: Arc::from(Vec::new()),
            lo: Vec3::ZERO,
            hi: Vec3::ZERO,
            model: None,
            stretch: Vec3::ONE,
            external: None,
        }
    }
}

/// What [`GameplayWorld`] keeps for barrier and force fields.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Barriers {
    fields: BTreeMap<EntityId, Field>,
    /// `en_bEnabled` of each force field.
    pub(super) force_fields: BTreeMap<EntityId, bool>,
    /// The volume and push of each force field that has them (T09-346).
    pub(super) volumes: BTreeMap<EntityId, crate::force_fields::ForceField>,
    /// Each placed character's `en_bcBarrierCollision`; one that is not here is mode 0.
    modes: BTreeMap<EntityId, BarrierCollision>,
}

impl Barriers {
    /// Whether each barrier field, then each force field, is on (T08-095).
    pub(super) fn switches(&self) -> impl Iterator<Item = bool> + '_ {
        let fields = self.fields.values().map(|f| f.enabled);
        fields.chain(self.force_fields.values().copied())
    }

    /// [`Self::switches`], to set.
    pub(super) fn switches_mut(&mut self) -> impl Iterator<Item = &mut bool> {
        let fields = self.fields.values_mut().map(|f| &mut f.enabled);
        fields.chain(self.force_fields.values_mut())
    }

    /// A placed character's barrier mode (mode 0 for one that is not listed).
    pub(super) fn mode_of(&self, id: EntityId) -> BarrierCollision {
        self.modes.get(&id).copied().unwrap_or_default()
    }
}

fn int_member(record: &Record, name: &str) -> Option<i64> {
    record.members.iter().find_map(|m| match &m.value {
        RecordValue::Int(v) if m.name == name => Some(*v),
        _ => None,
    })
}

fn stretch_of(record: &Record) -> Vec3 {
    let parts = record.members.iter().find_map(|m| match &m.value {
        RecordValue::Struct(members) if m.name == "ep_vStretch" => Some(members),
        _ => None,
    });
    let Some(parts) = parts else {
        return Vec3::ONE;
    };
    let get = |name: &str| {
        parts.iter().find_map(|p| match p.value {
            RecordValue::Float(v) if p.name == name => Some(v as f32),
            _ => None,
        })
    };
    Vec3::new(
        get("1").unwrap_or(1.0),
        get("2").unwrap_or(1.0),
        get("3").unwrap_or(1.0),
    )
}

/// The path of an external `.mdl` model (`ep_pmcModel` stored as a file name: 3 placed fields).
fn external_of(record: &Record) -> Option<String> {
    record.members.iter().find_map(|m| match &m.value {
        RecordValue::File(path) if m.name == "ep_pmcModel" => Some(path.clone()),
        _ => None,
    })
}

fn model_of(record: &Record) -> Option<u32> {
    record.members.iter().find_map(|m| match m.value {
        RecordValue::Ref(Some(id)) if m.name == "ep_pmcModel" => Some(id),
        _ => None,
    })
}

/// The triangles of a collision mesh, both windings for a double-sided surface.
fn collision_triangles(collision: &ss2_format_bmf::CollisionMesh) -> Vec<[Vec3; 3]> {
    let point = |i: u32| {
        collision
            .positions
            .get(i as usize)
            .map(|p| Vec3::new(p[0], p[1], p[2]))
    };
    let mut triangles: Vec<[Vec3; 3]> = Vec::with_capacity(collision.triangles.len());
    for (index, t) in collision.triangles.iter().enumerate() {
        let (Some(a), Some(b), Some(c)) = (point(t[0]), point(t[1]), point(t[2])) else {
            continue;
        };
        triangles.push([a, b, c]);
        // A double-sided surface turns towards whoever meets it: both windings.
        if collision.surface_of(index).is_some_and(|s| s.double_sided) {
            triangles.push([a, c, b]);
        }
    }
    triangles
}

/// The collision triangles of the embedded models `wanted` names (object ids of the world file),
/// in each model's own space. A model that cannot be read, is not embedded or has no collision
/// triangles is missing from the result.
fn read_models(
    wld: Option<&ss2_sim::wld_records::ParsedWld<'_>>,
    wanted: &BTreeSet<u32>,
) -> BTreeMap<u32, Vec<[Vec3; 3]>> {
    let mut out = BTreeMap::new();
    if wanted.is_empty() {
        return out;
    }
    let Some(wld) = wld else {
        return out;
    };
    for &id in wanted {
        let Ok(model) = ss2_format_mdl::Model::from_object(&wld.container, &wld.decoded, id) else {
            continue;
        };
        let ss2_format_mdl::MeshSource::Embedded(mesh) = model.mesh() else {
            continue;
        };
        let Some(collision) = mesh.collision.as_deref() else {
            continue;
        };
        let triangles = collision_triangles(collision);
        if !triangles.is_empty() {
            out.insert(id, triangles);
        }
    }
    out
}

/// The collision triangles of the external `.mdl` at `path` (its mesh is inside it or is an
/// external `.bmf`), in the model's own space.
fn read_external_model(vfs: &dyn Vfs, path: &str) -> Vec<[Vec3; 3]> {
    let read = |file: &str| vfs.read(&ss2_vfs::VfsPath::new(file).ok()?).ok();
    let Some(model) = read(path).and_then(|b| ss2_format_mdl::Model::from_bytes(&b).ok()) else {
        return Vec::new();
    };
    match model.mesh() {
        ss2_format_mdl::MeshSource::Embedded(mesh) => mesh
            .collision
            .as_deref()
            .map(collision_triangles)
            .unwrap_or_default(),
        ss2_format_mdl::MeshSource::External(bmf) => read(bmf)
            .and_then(|b| ss2_format_bmf::Mesh::from_bytes(&b).ok())
            .and_then(|m| m.collision.as_deref().map(collision_triangles))
            .unwrap_or_default(),
        ss2_format_mdl::MeshSource::None => Vec::new(),
    }
}

/// `local` scaled by `stretch`; a mirroring stretch turns the winding over, the front must stay
/// the front.
fn stretched(local: &[[Vec3; 3]], stretch: Vec3) -> Vec<[Vec3; 3]> {
    let mirrored = stretch.x * stretch.y * stretch.z < 0.0;
    local
        .iter()
        .map(|t| t.map(|p| p * stretch))
        .map(|[a, b, c]| if mirrored { [a, c, b] } else { [a, b, c] })
        .collect()
}

fn bounds_of(triangles: &[[Vec3; 3]]) -> (Vec3, Vec3) {
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = Vec3::splat(f32::MIN);
    for p in triangles.iter().flatten() {
        lo = lo.min(*p);
        hi = hi.max(*p);
    }
    (lo, hi)
}

impl GameplayWorld {
    /// Remember the barrier fields, force fields and character barrier modes among the records
    /// just spawned (called by [`Self::spawn_records`]). The fields' geometry follows with
    /// `attach_barrier_geometry`.
    pub(super) fn collect_barriers(&mut self, records: &[Record], report: &SpawnReport) {
        for (record, &(_, id)) in records.iter().zip(report.entities.iter()) {
            let Some(id) = id else { continue };
            match record.class.as_str() {
                "SBarrierFieldEntity" => {
                    self.barriers.fields.insert(
                        id,
                        Field {
                            enabled: int_member(record, "en_bEnabled").is_none_or(|v| v != 0),
                            custom: int_member(record, "en_bCustom").is_some_and(|v| v != 0),
                            triangles: Arc::from(Vec::new()),
                            lo: Vec3::ZERO,
                            hi: Vec3::ZERO,
                            model: model_of(record),
                            stretch: stretch_of(record),
                            external: external_of(record),
                        },
                    );
                }
                "CForceFieldEntity" => {
                    self.barriers
                        .force_fields
                        .insert(id, int_member(record, "en_bEnabled").is_none_or(|v| v != 0));
                }
                _ => {
                    if let Some(raw) = int_member(record, "en_bcBarrierCollision") {
                        self.barriers
                            .modes
                            .insert(id, BarrierCollision::from_raw(raw));
                    }
                }
            }
        }
    }

    /// A spawned copy passes the barriers its template does (the level's allies leave their
    /// huts through a field that keeps the player out).
    pub(super) fn copy_barrier_mode(&mut self, id: EntityId, template: &Record) {
        if let Some(raw) = int_member(template, "en_bcBarrierCollision") {
            self.barriers
                .modes
                .insert(id, BarrierCollision::from_raw(raw));
        }
    }

    /// Set a spawned character's barrier mode by its stored number (the spawner tweak
    /// `CSpawnerTweakBarrierCollision`, T09-345).
    pub(super) fn set_barrier_mode(&mut self, id: EntityId, raw: i64) {
        self.barriers
            .modes
            .insert(id, BarrierCollision::from_raw(raw));
    }

    /// Read each barrier field's collision mesh from the world file it was placed from (the
    /// bytes [`Self::spawn_level`] got), scaled by its stretch.
    pub(super) fn attach_barrier_geometry(
        &mut self,
        wld: Option<&ss2_sim::wld_records::ParsedWld<'_>>,
    ) {
        let wanted: BTreeSet<u32> = self
            .barriers
            .fields
            .values()
            .filter_map(|f| f.model)
            .collect();
        let models = read_models(wld, &wanted);
        for field in self.barriers.fields.values_mut() {
            let Some(local) = field.model.and_then(|m| models.get(&m)) else {
                continue;
            };
            let scaled = stretched(local, field.stretch);
            (field.lo, field.hi) = bounds_of(&scaled);
            field.triangles = scaled.into();
        }
    }

    /// Read the collision of the barrier fields whose model is an external `.mdl` (3 placed
    /// fields, among them `House_01_StairsBarrier.mdl`) through `vfs`, scaled by the field's
    /// stretch, as the embedded ones are. Each file is read once. Returns how many fields got
    /// triangles. `ss2-app` calls it with the other resolvers ([`Self::resolve_enemy_attacks`]).
    pub fn resolve_barrier_models(&mut self, vfs: &dyn Vfs) -> usize {
        let mut cache: BTreeMap<String, Vec<[Vec3; 3]>> = BTreeMap::new();
        let mut resolved = 0;
        for field in self.barriers.fields.values_mut() {
            let Some(path) = field.external.take() else {
                continue;
            };
            let local = cache
                .entry(path.clone())
                .or_insert_with(|| read_external_model(vfs, &path));
            if local.is_empty() {
                continue;
            }
            let scaled = stretched(local, field.stretch);
            (field.lo, field.hi) = bounds_of(&scaled);
            field.triangles = scaled.into();
            resolved += 1;
        }
        resolved
    }

    /// Give barrier field `id` its collision triangles (model space, already stretched), instead
    /// of reading them from the world file (`attach_barrier_geometry`). `false` when `id`
    /// is not a barrier field.
    pub fn set_barrier_triangles(&mut self, id: EntityId, triangles: Vec<[Vec3; 3]>) -> bool {
        let Some(field) = self.barriers.fields.get_mut(&id) else {
            return false;
        };
        (field.lo, field.hi) = bounds_of(&triangles);
        field.triangles = triangles.into();
        true
    }

    /// `Enable`/`Disable` of `SBarrierFieldEntity` and `CForceFieldEntity` (module docs): switch
    /// `en_bEnabled`, nothing else, at once.
    pub(super) fn barrier_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
    ) -> Option<ActionOutcome> {
        let enable = match name {
            "Enable" => true,
            "Disable" => false,
            _ => return None,
        };
        for &t in targets {
            if let Some(field) = self.barriers.fields.get_mut(&t) {
                field.enabled = enable;
            } else if let Some(on) = self.barriers.force_fields.get_mut(&t) {
                *on = enable;
            }
        }
        Some(ActionOutcome::Done)
    }

    /// `en_bEnabled` of barrier field `id` (`None` when it is not one).
    #[must_use]
    pub fn barrier_enabled(&self, id: EntityId) -> Option<bool> {
        self.barriers.fields.get(&id).map(|f| f.enabled)
    }

    /// `en_bEnabled` of force field `id` (`None` when it is not one).
    #[must_use]
    pub fn force_field_enabled(&self, id: EntityId) -> Option<bool> {
        self.barriers.force_fields.get(&id).copied()
    }

    /// How many barrier fields the level placed, and how many of them have collision triangles.
    #[must_use]
    pub fn barrier_counts(&self) -> (usize, usize) {
        let with = self
            .barriers
            .fields
            .values()
            .filter(|f| !f.triangles.is_empty())
            .count();
        (self.barriers.fields.len(), with)
    }

    /// How many force fields the level placed.
    #[must_use]
    pub fn force_field_count(&self) -> usize {
        self.barriers.force_fields.len()
    }

    /// `en_bcBarrierCollision` of a placed character (mode 0 for anything unlisted).
    #[must_use]
    pub fn barrier_mode(&self, id: EntityId) -> BarrierCollision {
        self.barriers.modes.get(&id).copied().unwrap_or_default()
    }

    /// The enabled barrier fields that have collision, where they stand now.
    #[must_use]
    pub fn barrier_set(&self) -> BarrierSet {
        let items = self
            .barriers
            .fields
            .iter()
            .filter(|(_, f)| f.enabled && !f.triangles.is_empty())
            .filter_map(|(id, f)| {
                let matrix = matrix_of(&self.model.world_transform(*id).ok()?);
                let corners = [
                    Vec3::new(f.lo.x, f.lo.y, f.lo.z),
                    Vec3::new(f.hi.x, f.lo.y, f.lo.z),
                    Vec3::new(f.lo.x, f.hi.y, f.lo.z),
                    Vec3::new(f.hi.x, f.hi.y, f.lo.z),
                    Vec3::new(f.lo.x, f.lo.y, f.hi.z),
                    Vec3::new(f.hi.x, f.lo.y, f.hi.z),
                    Vec3::new(f.lo.x, f.hi.y, f.hi.z),
                    Vec3::new(f.hi.x, f.hi.y, f.hi.z),
                ]
                .map(|c| matrix.transform_point3(c));
                Some(Active {
                    custom: f.custom,
                    triangles: Arc::clone(&f.triangles),
                    matrix,
                    lo: corners.iter().fold(Vec3::splat(f32::MAX), |m, p| m.min(*p)),
                    hi: corners.iter().fold(Vec3::splat(f32::MIN), |m, p| m.max(*p)),
                })
            })
            .collect();
        BarrierSet { items }
    }
}

#[cfg(test)]
#[path = "entities_barriers_tests.rs"]
mod tests;
