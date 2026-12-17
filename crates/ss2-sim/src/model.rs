//! The entity model: classes with behaviour, spawning from records, the lifecycle, parenting with
//! transforms and the think queue, on top of a [`World`] (roadmap T08-002, RFC 0009 and RFC 0014).
//!
//! [`World`] (RFC 0009) is data: entities, their class and properties, the parent tree.
//! [`EntityModel`] adds what makes entities *do* something, and stays engine-generic: the game's
//! classes are registered by gameplay code (T09), not here.
//!
//! * **Classes** ([`Classes`], [`ClassSpec`]): a class is its property schema (a [`ClassDesc`] in
//!   the [`ClassRegistry`]), the **record bindings** that fill its properties from a [`Record`]
//!   ([`MemberKey`]: by name, or by position) and an optional **constructor** of its
//!   [`Behavior`]. A class inherits its parent's bindings and constructor unless it gives its own.
//!   A class without a constructor is inert data.
//! * **Spawning from records** ([`EntityModel::spawn_records`]): one entity per record in record
//!   order, then parents, then entity references. A record whose class is not registered becomes an
//!   inert **placeholder** ([`PLACEHOLDER_CLASS`]) that keeps the class name; it is counted
//!   ([`SpawnReport::unknown`]), never an error.
//! * **Lifecycle**: `spawn` → `init` → `step` every tick → `destroy`. One tick
//!   ([`EntityModel::tick`]) runs, in this order:
//!   1. **init** of every entity spawned since the last tick, in spawn order (an entity spawned by
//!      an `init` is initialised in the same loop);
//!   2. **step** of every initialised entity, in creation order (`main-loop.md` 5.1: the step list
//!      is in insertion order, which equals the world's entity order);
//!   3. **think**: the [`ThinkQueue`] drained for this tick (`main-loop.md` 7);
//!   4. **destroy**: entities asked to go ([`EntityModel::destroy`]) during the tick go **now**,
//!      at its end, with their descendants, children before parents; until then they are alive
//!      (but no longer stepped or thought). `destroy` callbacks run for entities whose `init` ran.
//!
//!   [`EntityModel::register_systems`] puts 1–2 and 3 into [`Phase::Ai`] (steps before thinks, as
//!   `main-loop.md` maps them) and 4 into [`Phase::Cleanup`].
//! * **Parenting**: [`EntityModel::attach`] (optionally keeping the world placement), a local
//!   [`Transform`] per entity and [`EntityModel::world_transform`] = parent's world × local
//!   (`wld-root.md`, "Placement"). Destroying a parent destroys its children.
//!
//! Everything is deterministic: ordered maps and vectors, no clock; the same calls give the same
//! handles, callbacks and transforms on every machine.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::sync::Arc;

use crate::entity::{ClassId, EntityId};
use crate::record::{MemberKey, Record, to_property};
use crate::reflect::{
    ClassDesc, ClassRegistry, PropertyDesc, PropertyType, PropertyValue, RegistryError,
};
use crate::schedule::{Phase, Schedule, ScheduleError, TickContext};
use crate::think::{ThinkQueue, due_tick_after};
use crate::world::{SimpleWorld, World, WorldError};

/// The class of the inert stand-in for a record whose class is not registered. It has the
/// properties `source_class` (the record's class name) and `record` (the record id).
pub const PLACEHOLDER_CLASS: &str = "engine.Placeholder";

/// A rotation and a translation: `p' = rotation(p) + translation`.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Transform {
    /// A unit quaternion `(x, y, z, w)`, the file convention.
    pub rotation: [f32; 4],
    /// The translation.
    pub translation: [f32; 3],
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

fn qmul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let [ax, ay, az, aw] = a;
    let [bx, by, bz, bw] = b;
    [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

impl Transform {
    /// No rotation, no translation.
    pub const IDENTITY: Self = Self {
        rotation: [0.0, 0.0, 0.0, 1.0],
        translation: [0.0; 3],
    };

    /// A transform from its parts.
    pub const fn new(rotation: [f32; 4], translation: [f32; 3]) -> Self {
        Self {
            rotation,
            translation,
        }
    }

    /// A translation only.
    pub const fn from_translation(translation: [f32; 3]) -> Self {
        Self::new([0.0, 0.0, 0.0, 1.0], translation)
    }

    /// `p` rotated, then translated.
    pub fn apply(&self, p: [f32; 3]) -> [f32; 3] {
        let [x, y, z, w] = self.rotation;
        let r = qmul(
            qmul(self.rotation, [p[0], p[1], p[2], 0.0]),
            [-x, -y, -z, w],
        );
        [
            r[0] + self.translation[0],
            r[1] + self.translation[1],
            r[2] + self.translation[2],
        ]
    }

    /// `self × local`: the world placement of something placed at `local` relative to `self`.
    pub fn mul(&self, local: &Self) -> Self {
        Self::new(
            qmul(self.rotation, local.rotation),
            self.apply(local.translation),
        )
    }

    /// The inverse transform (for a unit rotation).
    pub fn inverse(&self) -> Self {
        let [x, y, z, w] = self.rotation;
        let inv = Self::new([-x, -y, -z, w], [0.0; 3]);
        let t = inv.apply(self.translation);
        Self::new(inv.rotation, [-t[0], -t[1], -t[2]])
    }
}

/// What an entity does. Every callback gets the entity's handle and the model, so it can read and
/// write properties, spawn, destroy and schedule thinks. A callback must not call
/// [`EntityModel::flush_destroyed`] or [`EntityModel::tick`].
pub trait Behavior<W: World = SimpleWorld>: Send {
    /// Once, at the start of the first tick after the spawn.
    fn init(&mut self, _me: EntityId, _model: &mut EntityModel<W>) {}
    /// Every tick after `init`, in creation order.
    fn step(&mut self, _me: EntityId, _model: &mut EntityModel<W>) {}
    /// When a think scheduled for the entity is due; `state` is what was scheduled.
    fn think(&mut self, _me: EntityId, _model: &mut EntityModel<W>, _state: u32) {}
    /// Once, at the end of the tick in which the entity (or an ancestor) was destroyed, if `init`
    /// ran.
    fn destroy(&mut self, _me: EntityId, _model: &mut EntityModel<W>) {}
}

/// Makes the behaviour of a new entity; it gets the record when spawned from one.
pub type Constructor<W> = Arc<dyn Fn(Option<&Record>) -> Box<dyn Behavior<W>> + Send + Sync>;

/// A class to register: its schema, record bindings and behaviour.
pub struct ClassSpec<W: World = SimpleWorld> {
    desc: ClassDesc,
    bindings: Vec<(String, MemberKey)>,
    ctor: Option<Constructor<W>>,
}

impl<W: World> ClassSpec<W> {
    /// A class with the schema `desc`, no bindings and the parent's behaviour.
    pub fn new(desc: ClassDesc) -> Self {
        Self {
            desc,
            bindings: Vec::new(),
            ctor: None,
        }
    }

    /// Fill `property` (this class's or an inherited one) from the record member `key`.
    #[must_use]
    pub fn bind(mut self, property: &str, key: MemberKey) -> Self {
        self.bindings.push((property.to_string(), key));
        self
    }

    /// Give the class a behaviour.
    #[must_use]
    pub fn behavior(
        mut self,
        ctor: impl Fn(Option<&Record>) -> Box<dyn Behavior<W>> + Send + Sync + 'static,
    ) -> Self {
        self.ctor = Some(Arc::new(ctor));
        self
    }
}

/// Why a class could not be registered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClassError {
    /// The schema was refused.
    Registry(RegistryError),
    /// A binding names a property the class does not have.
    UnknownProperty {
        /// The class.
        class: String,
        /// The property.
        property: String,
    },
}

impl fmt::Display for ClassError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Registry(e) => e.fmt(f),
            Self::UnknownProperty { class, property } => {
                write!(f, "class {class:?} has no property {property:?} to bind")
            }
        }
    }
}

impl std::error::Error for ClassError {}

struct ClassEntry<W: World> {
    /// `(property slot, member)`, sorted by slot.
    bindings: Vec<(usize, MemberKey)>,
    ctor: Option<Constructor<W>>,
}

/// The class registry with behaviour: name → schema, bindings and constructor.
pub struct Classes<W: World = SimpleWorld> {
    registry: ClassRegistry,
    entries: Vec<ClassEntry<W>>,
}

impl<W: World> Default for Classes<W> {
    fn default() -> Self {
        Self::new()
    }
}

impl<W: World> Classes<W> {
    /// A registry holding only [`PLACEHOLDER_CLASS`] (class id 0).
    pub fn new() -> Self {
        let mut c = Self {
            registry: ClassRegistry::new(),
            entries: Vec::new(),
        };
        c.register(ClassSpec::new(
            ClassDesc::new(PLACEHOLDER_CLASS)
                .property(PropertyDesc::new("source_class", PropertyType::Text))
                .property(PropertyDesc::new("record", PropertyType::U32)),
        ))
        .expect("the placeholder class is valid");
        c
    }

    /// Register a class; ids are given in registration order.
    pub fn register(&mut self, spec: ClassSpec<W>) -> Result<ClassId, ClassError> {
        let name = spec.desc.name.clone();
        let parent = spec
            .desc
            .parent
            .and_then(|p| self.entries.get(usize::from(p.0)));
        let mut bindings = parent.map(|p| p.bindings.clone()).unwrap_or_default();
        let ctor = spec.ctor.or_else(|| parent.and_then(|p| p.ctor.clone()));
        // Check the bindings against the schema before registering, so a refusal leaves nothing.
        let mut own = Vec::new();
        for (property, key) in spec.bindings {
            let slot = spec
                .desc
                .properties
                .iter()
                .position(|p| p.name == property)
                .map(|i| {
                    i + spec
                        .desc
                        .parent
                        .and_then(|p| self.registry.properties(p))
                        .map_or(0, <[_]>::len)
                })
                .or_else(|| {
                    spec.desc
                        .parent
                        .and_then(|p| self.registry.property_slot(p, &property))
                })
                .ok_or_else(|| ClassError::UnknownProperty {
                    class: name.clone(),
                    property: property.clone(),
                })?;
            own.push((slot, key));
        }
        let id = self
            .registry
            .register(spec.desc)
            .map_err(ClassError::Registry)?;
        for (slot, key) in own {
            bindings.retain(|(s, _)| *s != slot);
            bindings.push((slot, key));
        }
        bindings.sort_by_key(|(s, _)| *s);
        self.entries.push(ClassEntry { bindings, ctor });
        Ok(id)
    }

    /// The schemas.
    pub fn registry(&self) -> &ClassRegistry {
        &self.registry
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Life {
    /// Spawned, `init` not run yet.
    Spawned,
    /// `init` ran.
    Active,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(bound = "")]
struct Runtime<W: World> {
    id: EntityId,
    #[serde(skip)]
    behavior: Option<Box<dyn Behavior<W>>>,
    local: Transform,
    life: Life,
    doomed: bool,
}

/// What [`EntityModel::spawn_records`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpawnReport {
    /// The entity of each record, in record order (`None`: the world refused it, e.g. full).
    pub entities: Vec<(u32, Option<EntityId>)>,
    /// Records per class name, placeholders included.
    pub per_class: BTreeMap<String, usize>,
    /// Records per class name that is not registered (spawned as placeholders).
    pub unknown: BTreeMap<String, usize>,
    /// Bound properties set from a record member.
    pub members_set: usize,
    /// Bound properties whose member the record does not have (left at the default).
    pub members_missing: usize,
    /// Bound properties whose member does not fit the property's type (left at the default).
    pub members_unfit: usize,
    /// Entity references that point at no spawned record (set to the null entity).
    pub refs_unresolved: usize,
    /// Records attached to their parent record's entity.
    pub parents_linked: usize,
    /// Records whose parent was not spawned (left at the top).
    pub parents_missing: usize,
    /// Records the world refused.
    pub refused: usize,
}

/// Entities with behaviour: see the module documentation.
///
/// Serialized, it is its entities and their timing: the classes and behaviours are code, so a read
/// model has none until [`EntityModel::adopt_classes`].
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(bound(
    serialize = "W: serde::Serialize",
    deserialize = "W: serde::Deserialize<'de>"
))]
pub struct EntityModel<W: World = SimpleWorld> {
    world: W,
    #[serde(skip)]
    classes: Vec<ClassEntry<W>>,
    placeholder: ClassId,
    runtime: Vec<Option<Runtime<W>>>,
    /// Creation order; dead entries are pruned when entities are destroyed.
    #[serde(default)]
    order: Vec<EntityId>,
    #[serde(default)]
    pending_init: VecDeque<EntityId>,
    #[serde(default)]
    doomed: Vec<EntityId>,
    #[serde(default)]
    thinks: ThinkQueue,
    #[serde(default)]
    tick: u64,
    tick_hz: u32,
}

impl<W: World + Clone> EntityModel<W> {
    /// Take the classes of `from`, a model made with the same registrations.
    pub fn adopt_classes(&mut self, from: &Self) {
        self.classes = from
            .classes
            .iter()
            .map(|c| ClassEntry {
                bindings: c.bindings.clone(),
                ctor: c.ctor.clone(),
            })
            .collect();
    }

    /// A copy of the model; `None` when an entity has a behaviour, which cannot be copied.
    #[must_use]
    pub fn copy_without_behaviors(&self) -> Option<Self> {
        let runtime = self
            .runtime
            .iter()
            .map(|slot| match slot {
                Some(r) if r.behavior.is_some() => None,
                Some(r) => Some(Some(Runtime {
                    id: r.id,
                    behavior: None,
                    local: r.local,
                    life: r.life,
                    doomed: r.doomed,
                })),
                None => Some(None),
            })
            .collect::<Option<Vec<_>>>()?;
        let classes = self
            .classes
            .iter()
            .map(|c| ClassEntry {
                bindings: c.bindings.clone(),
                ctor: c.ctor.clone(),
            })
            .collect();
        Some(Self {
            world: self.world.clone(),
            classes,
            placeholder: self.placeholder,
            runtime,
            order: self.order.clone(),
            pending_init: self.pending_init.clone(),
            doomed: self.doomed.clone(),
            thinks: self.thinks.clone(),
            tick: self.tick,
            tick_hz: self.tick_hz,
        })
    }
}

impl EntityModel<SimpleWorld> {
    /// A model over a [`SimpleWorld`] at `tick_hz` ticks per second.
    pub fn simple(classes: Classes<SimpleWorld>, tick_hz: u32) -> Self {
        Self::new(classes, SimpleWorld::new, tick_hz)
    }
}

impl<W: World> EntityModel<W> {
    /// A model of `classes` over the world `make` builds from their registry.
    pub fn new(classes: Classes<W>, make: impl FnOnce(ClassRegistry) -> W, tick_hz: u32) -> Self {
        let placeholder = classes
            .registry
            .class_id(PLACEHOLDER_CLASS)
            .expect("Classes::new registers it");
        Self {
            world: make(classes.registry),
            classes: classes.entries,
            placeholder,
            runtime: Vec::new(),
            order: Vec::new(),
            pending_init: VecDeque::new(),
            doomed: Vec::new(),
            thinks: ThinkQueue::new(),
            tick: 0,
            tick_hz: tick_hz.max(1),
        }
    }

    /// The world (read only: spawn, destroy and parent through the model).
    pub fn world(&self) -> &W {
        &self.world
    }

    /// The class called `name`.
    pub fn class_id(&self, name: &str) -> Option<ClassId> {
        self.world.registry().class_id(name)
    }

    /// The tick being run, or the last one run.
    pub fn current_tick(&self) -> u64 {
        self.tick
    }

    fn rt(&self, id: EntityId) -> Option<&Runtime<W>> {
        self.runtime
            .get(id.index() as usize)?
            .as_ref()
            .filter(|r| r.id == id)
    }

    fn rt_mut(&mut self, id: EntityId) -> Option<&mut Runtime<W>> {
        self.runtime
            .get_mut(id.index() as usize)?
            .as_mut()
            .filter(|r| r.id == id)
    }

    fn checked(&self, id: EntityId) -> Result<&Runtime<W>, WorldError> {
        self.rt(id).ok_or(WorldError::Dead(id))
    }

    fn spawn_with(
        &mut self,
        class: ClassId,
        parent: Option<EntityId>,
        record: Option<&Record>,
    ) -> Result<EntityId, WorldError> {
        let entry = self
            .classes
            .get(usize::from(class.0))
            .ok_or(WorldError::UnknownClass(class))?;
        let ctor = entry.ctor.clone();
        let id = self.world.spawn(class, parent)?;
        let slot = id.index() as usize;
        if self.runtime.len() <= slot {
            self.runtime.resize_with(slot + 1, || None);
        }
        self.runtime[slot] = Some(Runtime {
            id,
            behavior: ctor.map(|c| c(record)),
            local: Transform::IDENTITY,
            life: Life::Spawned,
            doomed: false,
        });
        self.order.push(id);
        self.pending_init.push_back(id);
        Ok(id)
    }

    /// Spawn an entity of `class` under `parent`, with the class defaults and an identity local
    /// transform. Its `init` runs at the start of the next tick.
    pub fn spawn(
        &mut self,
        class: ClassId,
        parent: Option<EntityId>,
    ) -> Result<EntityId, WorldError> {
        self.spawn_with(class, parent, None)
    }

    /// Ask for `id` and its descendants to be destroyed at the end of the tick (or by the next
    /// [`EntityModel::flush_destroyed`]). Asking twice is harmless.
    pub fn destroy(&mut self, id: EntityId) -> Result<(), WorldError> {
        let rt = self.rt_mut(id).ok_or(WorldError::Dead(id))?;
        if !rt.doomed {
            rt.doomed = true;
            self.doomed.push(id);
        }
        Ok(())
    }

    /// Whether the handle is a living entity (true until a requested destroy is carried out).
    pub fn is_alive(&self, id: EntityId) -> bool {
        self.rt(id).is_some()
    }

    /// Whether the entity is waiting to be destroyed at the end of the tick.
    pub fn is_doomed(&self, id: EntityId) -> bool {
        self.rt(id).is_some_and(|r| r.doomed)
    }

    /// The living entities in creation order.
    pub fn entities(&self) -> Vec<EntityId> {
        self.order
            .iter()
            .copied()
            .filter(|&e| self.is_alive(e))
            .collect()
    }

    /// A property by name.
    pub fn get(&self, id: EntityId, property: &str) -> Result<PropertyValue, WorldError> {
        self.world.get(id, property)
    }

    /// Set a property by name.
    pub fn set(
        &mut self,
        id: EntityId,
        property: &str,
        value: PropertyValue,
    ) -> Result<(), WorldError> {
        self.world.set(id, property, value)
    }

    /// The placement relative to the parent (to the world for a top entity).
    pub fn local_transform(&self, id: EntityId) -> Result<Transform, WorldError> {
        Ok(self.checked(id)?.local)
    }

    /// Set the placement relative to the parent.
    pub fn set_local_transform(&mut self, id: EntityId, t: Transform) -> Result<(), WorldError> {
        self.rt_mut(id).ok_or(WorldError::Dead(id))?.local = t;
        Ok(())
    }

    /// The placement in the world: the parent's world placement × the local one.
    pub fn world_transform(&self, id: EntityId) -> Result<Transform, WorldError> {
        let mut t = self.checked(id)?.local;
        let mut up = self.world.parent_of(id)?;
        while let Some(p) = up {
            t = self.checked(p)?.local.mul(&t);
            up = self.world.parent_of(p)?;
        }
        Ok(t)
    }

    /// Place the entity in the world (its local transform becomes relative to its parent).
    pub fn set_world_transform(&mut self, id: EntityId, t: Transform) -> Result<(), WorldError> {
        let local = match self.world.parent_of(id)? {
            Some(p) => self.world_transform(p)?.inverse().mul(&t),
            None => t,
        };
        self.set_local_transform(id, local)
    }

    /// Move `child` under `parent` (`None`: to the top). With `keep_world` the child stays where it
    /// is in the world (its local transform is recomputed); otherwise its local transform is kept
    /// and it moves with the new parent. A cycle is refused.
    pub fn attach(
        &mut self,
        child: EntityId,
        parent: Option<EntityId>,
        keep_world: bool,
    ) -> Result<(), WorldError> {
        let before = self.world_transform(child)?;
        if let Some(p) = parent {
            self.checked(p)?;
        }
        self.world.set_parent(child, parent)?;
        if keep_world {
            self.set_world_transform(child, before)?;
        }
        Ok(())
    }

    /// The parent of an entity.
    pub fn parent_of(&self, id: EntityId) -> Result<Option<EntityId>, WorldError> {
        self.world.parent_of(id)
    }

    /// Every entity directly parented to `id` (roadmap T07-057: a mover's own children, the
    /// data's "parent for other entities" rule, `docs/re/mechanism-classes-movers.md` section 3).
    pub fn children_of(&self, id: EntityId) -> Result<Vec<EntityId>, WorldError> {
        self.world.children_of(id)
    }

    /// Schedule `id` to think `state` at `due_tick`, replacing its pending think.
    pub fn think_at(&mut self, id: EntityId, due_tick: u64, state: u32) -> Result<(), WorldError> {
        self.checked(id)?;
        self.thinks.set(id, due_tick, state);
        Ok(())
    }

    /// Schedule `id` to think `state` `seconds` from the current tick (`main-loop.md` 7:
    /// `now + round(seconds × tick_hz)`; a delay that rounds to zero is due in this tick's drain).
    pub fn think_after(
        &mut self,
        id: EntityId,
        seconds: f32,
        state: u32,
    ) -> Result<(), WorldError> {
        let due = due_tick_after(self.tick, seconds, self.tick_hz);
        self.think_at(id, due, state)
    }

    /// Cancel the pending think of `id`.
    pub fn clear_think(&mut self, id: EntityId) -> bool {
        self.thinks.clear(id)
    }

    /// The pending think of `id`: due tick and state.
    pub fn pending_think(&self, id: EntityId) -> Option<(u64, u32)> {
        self.thinks.pending(id)
    }

    /// Run one callback of `id`'s behaviour, if it has one and is still alive.
    fn call(&mut self, id: EntityId, f: impl FnOnce(&mut dyn Behavior<W>, &mut Self)) {
        let Some(mut b) = self.rt_mut(id).and_then(|r| r.behavior.take()) else {
            return;
        };
        f(b.as_mut(), self);
        if let Some(r) = self.rt_mut(id) {
            r.behavior = Some(b);
        }
    }

    /// Run `init` for every entity spawned since the last call, in spawn order.
    pub fn run_inits(&mut self) {
        while let Some(id) = self.pending_init.pop_front() {
            let Some(rt) = self.rt_mut(id) else { continue };
            if rt.doomed || rt.life != Life::Spawned {
                continue;
            }
            rt.life = Life::Active;
            self.call(id, |b, m| b.init(id, m));
        }
    }

    /// Run `step` for every initialised entity that is not doomed, in creation order.
    pub fn run_steps(&mut self) {
        let n = self.order.len();
        for i in 0..n {
            let id = self.order[i];
            if self
                .rt(id)
                .is_some_and(|r| r.life == Life::Active && !r.doomed)
            {
                self.call(id, |b, m| b.step(id, m));
            }
        }
    }

    /// Drain the think queue for the current tick. Thinks of dead or doomed entities are dropped.
    pub fn run_thinks(&mut self) {
        while let Some(t) = self.thinks.pop_due(self.tick) {
            if self.rt(t.entity).is_some_and(|r| !r.doomed) {
                self.call(t.entity, |b, m| b.think(t.entity, m, t.state));
            }
        }
    }

    /// Every entity of the subtree of `root`, parents before children, by slot within a parent.
    fn subtree(&self, root: EntityId) -> Vec<EntityId> {
        let mut out = vec![root];
        let mut next = 0;
        while next < out.len() {
            if let Ok(children) = self.world.children_of(out[next]) {
                out.extend(children);
            }
            next += 1;
        }
        out
    }

    /// Carry out the requested destroys: `destroy` callbacks deepest first, then the entities and
    /// their descendants are removed. Destroys requested by those callbacks are carried out too.
    /// Returns how many entities went.
    pub fn flush_destroyed(&mut self) -> usize {
        let mut gone = 0;
        while !self.doomed.is_empty() {
            for root in std::mem::take(&mut self.doomed) {
                if !self.is_alive(root) {
                    continue; // went with an ancestor
                }
                let mut called = BTreeSet::new();
                loop {
                    let tree = self.subtree(root);
                    let fresh: Vec<EntityId> =
                        tree.into_iter().filter(|e| !called.contains(e)).collect();
                    if fresh.is_empty() {
                        break;
                    }
                    for &e in fresh.iter().rev() {
                        called.insert(e);
                        if let Some(r) = self.rt_mut(e) {
                            r.doomed = true;
                            if r.life == Life::Active {
                                self.call(e, |b, m| b.destroy(e, m));
                            }
                        }
                    }
                }
                let tree = self.subtree(root);
                if self.world.despawn(root).is_ok() {
                    for e in tree {
                        self.thinks.clear(e);
                        if let Some(slot) = self.runtime.get_mut(e.index() as usize) {
                            *slot = None;
                        }
                        gone += 1;
                    }
                }
            }
        }
        if gone > 0 {
            let runtime = &self.runtime;
            self.order.retain(|e| {
                runtime
                    .get(e.index() as usize)
                    .and_then(Option::as_ref)
                    .is_some_and(|r| r.id == *e)
            });
        }
        gone
    }

    /// One whole tick: inits, steps, thinks, destroys (see the module documentation).
    pub fn tick(&mut self, ctx: &TickContext) {
        self.begin_tick(ctx);
        self.run_inits();
        self.run_steps();
        self.run_thinks();
        self.flush_destroyed();
    }

    fn begin_tick(&mut self, ctx: &TickContext) {
        self.tick = ctx.tick;
        self.tick_hz = ctx.tick_hz.max(1);
    }

    /// Add the model's systems to a schedule over the model: `entities.step` (inits, then steps)
    /// and `entities.think` in [`Phase::Ai`] at orders −100 and 100, `entities.destroy` in
    /// [`Phase::Cleanup`] at order 1000. Other `Ai` systems between −100 and 100 run after the steps
    /// and before the thinks.
    pub fn register_systems(schedule: &mut Schedule<Self>) -> Result<(), ScheduleError>
    where
        W: 'static,
    {
        schedule.add(Phase::Ai, "entities.step", -100, |m: &mut Self, ctx| {
            m.begin_tick(ctx);
            m.run_inits();
            m.run_steps();
        })?;
        schedule.add(Phase::Ai, "entities.think", 100, |m: &mut Self, ctx| {
            m.begin_tick(ctx);
            m.run_thinks();
        })?;
        schedule.add(
            Phase::Cleanup,
            "entities.destroy",
            1000,
            |m: &mut Self, _| {
                m.flush_destroyed();
            },
        )?;
        Ok(())
    }

    /// Spawn one entity per record, in record order: the class the record names (or a placeholder),
    /// its bound properties from the record's members, its placement as the local transform, then
    /// the parent links (the placement is relative to the parent) and the entity references between
    /// records.
    /// Problems are counted in the report; nothing here fails.
    pub fn spawn_records(&mut self, records: &[Record]) -> SpawnReport {
        let mut report = SpawnReport::default();
        let mut ids: BTreeMap<u32, EntityId> = BTreeMap::new();
        let mut refs: Vec<(EntityId, String, usize, usize)> = Vec::new();
        for (ri, record) in records.iter().enumerate() {
            *report.per_class.entry(record.class.clone()).or_insert(0) += 1;
            let known = self.class_id(&record.class);
            let class = known.unwrap_or(self.placeholder);
            let Ok(id) = self.spawn_with(class, None, Some(record)) else {
                report.refused += 1;
                report.entities.push((record.id, None));
                continue;
            };
            report.entities.push((record.id, Some(id)));
            ids.insert(record.id, id);
            if let Some(t) = record.placement {
                self.runtime[id.index() as usize]
                    .as_mut()
                    .expect("just spawned")
                    .local = t;
            }
            if known.is_none() {
                *report.unknown.entry(record.class.clone()).or_insert(0) += 1;
                let _ = self.world.set(
                    id,
                    "source_class",
                    PropertyValue::Text(record.class.clone()),
                );
                let _ = self.world.set(id, "record", PropertyValue::U32(record.id));
                continue;
            }
            let bindings = &self.classes[usize::from(class.0)].bindings;
            let props = self.world.registry().properties(class).unwrap_or_default();
            let mut writes = Vec::new();
            for (bi, (slot, key)) in bindings.iter().enumerate() {
                let desc = &props[*slot];
                let Some(value) = record.find(key) else {
                    report.members_missing += 1;
                    continue;
                };
                if desc.ty == PropertyType::Entity {
                    refs.push((id, desc.name.clone(), ri, bi));
                    continue;
                }
                match to_property(value, desc.ty, &|_| None) {
                    Some(v) => writes.push((desc.name.clone(), v)),
                    None => report.members_unfit += 1,
                }
            }
            for (name, v) in writes {
                if self.world.set(id, &name, v).is_ok() {
                    report.members_set += 1;
                }
            }
        }
        for record in records {
            let (Some(parent), Some(&child)) = (record.parent, ids.get(&record.id)) else {
                continue;
            };
            match ids.get(&parent) {
                Some(&p) if self.attach(child, Some(p), false).is_ok() => {
                    report.parents_linked += 1
                }
                _ => report.parents_missing += 1,
            }
        }
        for (id, name, ri, bi) in refs {
            let class = self.world.class_of(id).expect("spawned above");
            let key = &self.classes[usize::from(class.0)].bindings[bi].1;
            let value = records[ri].find(key).expect("found above");
            if let crate::record::RecordValue::Ref(Some(target)) = value
                && !ids.contains_key(target)
            {
                report.refs_unresolved += 1;
            }
            let converted = to_property(value, PropertyType::Entity, &|r| ids.get(&r).copied());
            if converted.is_some_and(|v| self.world.set(id, &name, v).is_ok()) {
                report.members_set += 1;
            } else {
                report.members_unfit += 1;
            }
        }
        report
    }
}
