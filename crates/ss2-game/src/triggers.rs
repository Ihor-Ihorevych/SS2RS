//! Triggers and the gameplay event system (roadmap T09-021): named events/triggers from a source
//! entity to a target, delayed sends drained in tick/sequence order, and the trigger-area volumes
//! that raise them.
//!
//! Specs: `docs/re/trigger-area-rules.md` section 2 (`CDetectorAreaEntity::OnHullTouched`),
//! `docs/re/mechanism-classes-triggers.md` section 2, `docs/re/wld-macro.md` (the macro vocabulary
//! a named event feeds — the interpreter itself is **not** this slice, see below),
//! `docs/re/main-loop.md` sections 5.1/7 (the think queue a delayed send maps onto).
//!
//! ## Design
//!
//! The delivery channel is [`ss2_sim::EventBus`] (roadmap T08-028), not a bespoke queue: it is
//! already the engine-generic, sim-safe, deterministic "something happened, deliver it to
//! subscribers, optionally delayed" primitive `main-loop.md` section 7's think queue maps onto at
//! the gameplay layer (same due-tick-then-sequence order, same "no clock, no hash map" rule). This
//! module's own job is the *vocabulary* ([`GameEvent`]) and the *sources* ([`TriggerArea`]), not a
//! second copy of that plumbing.
//!
//! [`TriggerRouter`] owns one [`EventBus`] (events are delivered into a [`TriggerSink`] that just
//! records them — classifying a delivered [`GameEvent::Trigger`]'s target class needs the entity
//! model, which the sink does not have, so [`crate::entities::GameplayWorld::think_triggers`]
//! drains [`TriggerTickReport::delivered`] itself and does that classification) and the spawned
//! [`TriggerArea`]s, keyed by their own entity.
//!
//! **Normal mode is "once" (until [`recharge`]), custom mode is "multi"** per entity
//! (`trigger-area-rules.md` section 2): a normal detector's [`TriggerArea::activated`] latches
//! after the first entry and [`enter_point`] then does nothing until [`recharge`] clears it; a
//! custom detector instead keeps a [`TriggerArea::registered`] list and [`touch_custom`] fires
//! once **per registered entity**, removing it, so several different entities can each still fire
//! their own "once" while the detector as a whole keeps working ("multi").
//!
//! **A door's detection hull is not a detector**: [`TriggerArea::door`] areas have no latch. The
//! original calls the door's `OnHullTouched` for every touch, which opens a closed or closing door
//! and restarts an open one's auto-close; a latched area opened each door once per level, so the
//! Simbas sent out of the huts of `1_8_bossarena` after the first ones stayed behind shut doors
//! (owner, live play). Such an area raises no `"Activated"`.
//!
//! **Activator filter** (T09-071): [`TriggerArea::players_only`] is read from the record
//! (`ep_bPlayersOnly`) and now actually gates entry — [`TriggerRouter::think`] takes every live
//! toucher (the player, now a real [`EntityId`] via `crate::entities::GameplayWorld`'s player
//! record, and every puppet) tagged with whether it is a player, and a `players_only` area simply
//! never tests a non-player's point against its hull (`trigger-area-rules.md` section 2's own
//! "`playerdetector` when `ep_bPlayersOnly`" collision category: a puppet's hull never even
//! touches one). [`TriggerArea::last_activator`] is the toucher's own id, so
//! `crate::macros::MacroHost::call`'s `GetLastActivator` can finally answer with the player or
//! the puppet that triggered, not only `Some`/`None`. No other **condition** (the macro boolean
//! expressions — `every`, `times`, comparisons, `wld-macro.md`) is evaluated here: the macro
//! interpreter does that (`crate::macros`, T09-070), fed this module's named events.
//!
//! **Targets**: [`GameEvent::Trigger`] is the generic "call this entity's `OnTrigger`" delivery.
//! `crate::entities::GameplayWorld` acts on it for a door, an animated mover and a chapter (the
//! chapter's activation, `entities_chapters.rs`); any other target is counted by its class name
//! (`GameplayWorld::trigger_unsupported_targets`), not actioned — an honest "recognised, not yet
//! wired" count, the same spirit as the macro interpreter's own "log the unsupported ones, with
//! counts".
//!
//! **Shapes**: an area is the detector's own primitive ([`AreaShape`]: sphere, box, cylinder or
//! capsule, turned with the detector). The original's touch is a contact between that hull and the
//! toucher's: the player is tested with its own hull ([`crate::player_hull`], a capsule 1 m across
//! standing on the feet), so a volume that starts above the ground is entered by walking under
//! it. A puppet is tested with its model's hull ([`Toucher::puppet`]; a hull wider than it is
//! tall is a ball of its radius round its middle, **simplification**).

use std::collections::BTreeMap;

use ss2_core::math::{Quat, Vec3};
use ss2_physics::query::{
    ColliderId, DynamicCollider, PhysMaterialId, QueryFilter, QueryWorld, Shape, SpatialQuery,
};
use ss2_physics::spatial::Layers;
use ss2_sim::{Audience, BusConfig, EntityId, EventBus, due_tick_after};

use crate::player_hull::{PLAYER_HULL_RADIUS, PlayerHull};

/// How many times [`TriggerArea::touches`] narrows down the point of a toucher's axis nearest to
/// the volume (each takes a third off: 32 of them leave less than a millionth of its length).
const NEAREST_STEPS: usize = 32;

/// How far apart the places are at which a toucher's way since the last tick is tested, metres:
/// less than any player's width, so that no area fits between two of them.
const WAY_STEP: f32 = 0.5;

/// One thing that may touch a trigger area this tick: everything within `radius` of the line
/// between the two ends of `axis` (equal ends and no radius: a point).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Toucher {
    /// Whose it is.
    pub entity: EntityId,
    /// The ends of the capsule's straight part.
    pub axis: (Vec3, Vec3),
    /// The capsule's radius.
    pub radius: f32,
    /// Whether it is a player (a `players_only` area tests nothing else).
    pub is_player: bool,
    /// The way it came since the last tick: what it passed on it was touched too.
    pub came: Vec3,
}

impl Toucher {
    /// The one point `at`.
    #[must_use]
    pub const fn point(entity: EntityId, at: Vec3, is_player: bool) -> Self {
        Self {
            entity,
            axis: (at, at),
            radius: 0.0,
            is_player,
            came: Vec3::ZERO,
        }
    }

    /// A puppet's hull: the upright capsule `hull` on a puppet whose feet are at `feet`.
    #[must_use]
    pub fn puppet(entity: EntityId, hull: &crate::hull::Hull, feet: Vec3) -> Self {
        let middle = (hull.bottom + hull.top) * 0.5;
        let half = ((hull.top - hull.bottom) * 0.5 - hull.radius).max(0.0);
        Self {
            entity,
            axis: (
                feet + Vec3::Y * (middle - half),
                feet + Vec3::Y * (middle + half),
            ),
            radius: hull.radius.max(0.0),
            is_player: false,
            came: Vec3::ZERO,
        }
    }

    /// A player's hull.
    #[must_use]
    pub fn player(entity: EntityId, hull: &PlayerHull) -> Self {
        Self {
            entity,
            axis: hull.axis(),
            radius: PLAYER_HULL_RADIUS,
            is_player: true,
            came: Vec3::ZERO,
        }
    }
}

impl From<(EntityId, Vec3, bool)> for Toucher {
    /// `(entity, point, is_player)`.
    fn from((entity, at, is_player): (EntityId, Vec3, bool)) -> Self {
        Self::point(entity, at, is_player)
    }
}

/// The gameplay event vocabulary this slice delivers (module docs).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum GameEvent {
    /// The generic "notify this entity" delivery (`OnTrigger(source)` in the spec's own naming):
    /// a trigger area's bound target, or a future sender's own target.
    Trigger {
        /// The entity to notify.
        target: EntityId,
        /// Who caused it, when known (`None`: the player — module docs — or not tracked).
        source: Option<EntityId>,
    },
    /// A named macro-vocabulary event (`Send event Obj.Name`, `docs/re/wld-macro.md`): matched by
    /// the macro interpreter's `On (event(...))` handlers and condition `Wait`s
    /// (`crate::macros`, T09-070) by name and by the object it is on.
    Named {
        /// The event's name (`"Activated"`, `"CustomDetection"`, …).
        name: String,
        /// The object the event is on, when the sender names one.
        object: Option<EntityId>,
    },
}

/// Where delivered events land: a plain recorder (module docs on why classification happens one
/// level up, in `GameplayWorld`, not here).
#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct TriggerSink {
    log: Vec<GameEvent>,
}

impl TriggerSink {
    fn record(&mut self, event: &GameEvent, _outbox: &mut ss2_sim::Outbox<GameEvent>) {
        self.log.push(event.clone());
    }
}

/// One spawned `CDetectorAreaEntity` (`trigger-area-rules.md` section 2,
/// `mechanism-classes-triggers.md` section 2): a volume that raises `"Activated"`/
/// `"CustomDetection"` and notifies its bound target when something enters.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TriggerArea {
    /// `ep_hepTarget` (`CDetectorAreaProperties.2`): the entity to notify on entry, if any (3 of
    /// 1,077 detectors in the retail data have one).
    pub target: Option<EntityId>,
    /// `ep_bPlayersOnly` (`.3`): module docs on the current activator-filter limitation.
    pub players_only: bool,
    /// `ep_bCustomEventDetectorArea`: normal (one-shot until [`recharge`]) vs custom (per-entity
    /// registration, module docs).
    pub custom: bool,
    /// A door's own detection hull (`CDoorEntity::OnHullTouched`, `door-mover-rules.md` section
    /// 4), not a detector: no latch and no `"Activated"`; every tick something touches it, its
    /// [`Self::target`] (the door) is touched again (module docs).
    pub door: bool,
    /// The volume's centre (this entity's own world placement).
    pub position: Vec3,
    /// The volume's bounding radius: a sphere's own radius, the distance from the centre to a
    /// box's corner, … ([`AreaShape`]), or [`DEFAULT_TRIGGER_RADIUS`] when the record carries
    /// nothing usable.
    pub radius: f32,
    /// The volume's shape (`CPrimitiveDesc`, [`AreaShape`]); [`AreaShape::Sphere`] tests
    /// [`Self::radius`] alone.
    pub shape: AreaShape,
    /// `en_bActivated`: normal mode's one-shot latch (false = armed). Unused in custom mode.
    pub activated: bool,
    /// Who last touched the hull (`en_henLastActivator`); `None` until the first touch.
    pub last_activator: Option<EntityId>,
    /// `en_eaCustomDetections`: entities a script registered for custom mode (empty in the
    /// retail data's own stored state — module docs: a script populates it at run time).
    pub registered: Vec<EntityId>,
}

/// The shape of a detector's volume, from its `CPrimitiveDesc` (`docs/re/wld-geometry.md`,
/// "Primitive descriptors": type 0 sphere, 1 box, 2 capsule, 3 cylinder). The three numbers are
/// **full sizes** — a sphere's diameter, a box's width, height and depth, a cylinder's diameter
/// and height: the engine's own bounding box of a primitive is each number times plus and minus
/// one half, for every type, and a box's volume is the plain product of the three (`GetVolume`,
/// `GetBoundingBox`; the 0.5 is a constant of `Core.dll`'s data section).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum AreaShape {
    /// A ball of [`TriggerArea::radius`] around the centre.
    Sphere,
    /// A box with these half-extents along the area's own x, y and z axes.
    Box {
        /// Half the width, height and depth.
        half_extents: Vec3,
        /// The area's world orientation.
        rotation: Quat,
    },
    /// A cylinder (flat caps) or capsule (round caps) along the area's own y axis.
    Cylinder {
        /// The radius.
        radius: f32,
        /// Half the length of the straight part.
        half_height: f32,
        /// Round caps of `radius` beyond the straight part.
        capsule: bool,
        /// The area's world orientation.
        rotation: Quat,
    },
}

impl AreaShape {
    /// The shape of a `CPrimitiveDesc` of `kind` with the three stored sizes, at `rotation`, and
    /// its bounding radius; `None` for an unknown kind or a size that is not a positive number.
    #[must_use]
    pub fn from_primitive(kind: i64, sizes: [f32; 3], rotation: Quat) -> Option<(Self, f32)> {
        let half = |k: usize| {
            let v = sizes[k] * 0.5;
            (v.is_finite() && v > 0.0).then_some(v)
        };
        match kind {
            0 => {
                let r = half(0)?;
                Some((Self::Sphere, r))
            }
            1 => {
                let h = Vec3::new(half(0)?, half(1)?, half(2)?);
                Some((
                    Self::Box {
                        half_extents: h,
                        rotation,
                    },
                    h.length(),
                ))
            }
            2 | 3 => {
                let (radius, half_height) = (half(0)?, half(1)?);
                let capsule = kind == 2;
                let bound = if capsule {
                    half_height + radius
                } else {
                    radius.hypot(half_height)
                };
                Some((
                    Self::Cylinder {
                        radius,
                        half_height,
                        capsule,
                        rotation,
                    },
                    bound,
                ))
            }
            _ => None,
        }
    }
}

impl TriggerArea {
    /// Whether `point` is inside the volume ([`Self::shape`]).
    #[must_use]
    pub fn contains(&self, point: Vec3) -> bool {
        let d = point - self.position;
        if d.length() > self.radius {
            return false;
        }
        match self.shape {
            AreaShape::Sphere => true,
            AreaShape::Box {
                half_extents,
                rotation,
            } => {
                let l = rotation.inverse() * d;
                l.x.abs() <= half_extents.x
                    && l.y.abs() <= half_extents.y
                    && l.z.abs() <= half_extents.z
            }
            AreaShape::Cylinder {
                radius,
                half_height,
                capsule,
                rotation,
            } => {
                let l = rotation.inverse() * d;
                let radial = l.x.hypot(l.z);
                if l.y.abs() <= half_height {
                    radial <= radius
                } else if capsule {
                    let cap = Vec3::new(0.0, half_height.copysign(l.y), 0.0);
                    (l - cap).length() <= radius
                } else {
                    false
                }
            }
        }
    }
}

impl TriggerArea {
    /// How far `point` is from the volume, metres: nothing inside it.
    #[must_use]
    pub fn distance_to(&self, point: Vec3) -> f32 {
        let d = point - self.position;
        match self.shape {
            AreaShape::Sphere => (d.length() - self.radius).max(0.0),
            AreaShape::Box {
                half_extents,
                rotation,
            } => {
                let l = rotation.inverse() * d;
                (l - l.clamp(-half_extents, half_extents)).length()
            }
            AreaShape::Cylinder {
                radius,
                half_height,
                capsule,
                rotation,
            } => {
                let l = rotation.inverse() * d;
                if capsule {
                    let axis = Vec3::new(0.0, l.y.clamp(-half_height, half_height), 0.0);
                    ((l - axis).length() - radius).max(0.0)
                } else {
                    let radial = (l.x.hypot(l.z) - radius).max(0.0);
                    let along = (l.y.abs() - half_height).max(0.0);
                    radial.hypot(along)
                }
            }
        }
    }

    /// Whether `toucher`'s capsule (a point: [`Self::contains`]) touches the volume, or did on its
    /// way since the last tick (T09-948: many detectors are walls 1 m thick, and a fast ride
    /// passes that in one slow frame).
    #[must_use]
    pub fn touches(&self, toucher: &Toucher) -> bool {
        let steps = (toucher.came.length() / WAY_STEP).ceil().max(1.0) as usize;
        (0..steps).any(|i| self.touches_at(toucher, -toucher.came * (i as f32 / steps as f32)))
    }

    /// Whether `toucher`'s capsule, moved by `off`, touches the volume.
    fn touches_at(&self, toucher: &Toucher, off: Vec3) -> bool {
        let (a, b) = (toucher.axis.0 + off, toucher.axis.1 + off);
        if a == b && toucher.radius <= 0.0 {
            return self.contains(a);
        }
        // Too far off to touch, whatever the shape.
        let reach = self.radius + toucher.radius + (b - a).length() * 0.5;
        if (a.lerp(b, 0.5) - self.position).length_squared() > reach * reach {
            return false;
        }
        // Every shape is convex, so the distance to it falls and then rises along the axis.
        let (mut low, mut high) = (0.0_f32, 1.0_f32);
        for _ in 0..NEAREST_STEPS {
            let third = (high - low) / 3.0;
            let (first, second) = (low + third, high - third);
            if self.distance_to(a.lerp(b, first)) <= self.distance_to(a.lerp(b, second)) {
                high = second;
            } else {
                low = first;
            }
        }
        self.distance_to(a.lerp(b, (low + high) * 0.5)) <= toucher.radius
    }

    /// Whether the hull `shape` at `at` touches the volume, both turned as they are (T09-867: a
    /// prop in a detector). Two cylinders are taken by their boxes (**stand-in**).
    #[must_use]
    pub fn touches_shape(&self, shape: &Shape, at: Vec3) -> bool {
        let bounds = shape.bounds_at(at);
        if !self.touches_box(bounds.min, bounds.max) {
            return false;
        }
        let volume = match self.shape {
            AreaShape::Sphere => Shape::Sphere {
                radius: self.radius,
            },
            AreaShape::Box {
                half_extents,
                rotation,
            } => Shape::TurnedBox {
                half_extents,
                rotation,
            },
            AreaShape::Cylinder {
                radius,
                half_height,
                capsule: true,
                rotation,
            } => Shape::TurnedCapsule {
                half_height,
                radius,
                rotation,
            },
            AreaShape::Cylinder {
                radius,
                half_height,
                capsule: false,
                rotation,
            } => Shape::Cylinder {
                half_height,
                radius,
                rotation,
            },
        };
        // A cylinder is met by another shape, it does not probe.
        let ((probe, from), (met, there)) = if matches!(shape, Shape::Cylinder { .. }) {
            ((volume, self.position), (*shape, at))
        } else {
            ((*shape, at), (volume, self.position))
        };
        let mut world = QueryWorld::new();
        world.set_dynamic(vec![DynamicCollider {
            id: ColliderId(0),
            layers: Layers::ALL,
            shape: met,
            position: there,
            material: PhysMaterialId::default(),
        }]);
        let mut touched = Vec::new();
        world
            .overlap(&probe, from, &QueryFilter::default(), &mut touched)
            .is_err()
            || !touched.is_empty()
    }

    /// Whether a box of the world's axes from `low` to `high` meets the volume's own such box
    /// (T09-158: how a prop's hull touches a detector; a turned volume is taken by its box).
    #[must_use]
    pub fn touches_box(&self, low: Vec3, high: Vec3) -> bool {
        let reach = |rotation: Quat, half: Vec3| {
            (rotation * Vec3::X).abs() * half.x
                + (rotation * Vec3::Y).abs() * half.y
                + (rotation * Vec3::Z).abs() * half.z
        };
        match self.shape {
            AreaShape::Sphere => {
                self.position.distance(self.position.clamp(low, high)) <= self.radius
            }
            AreaShape::Box {
                half_extents,
                rotation,
            } => {
                let half = reach(rotation, half_extents);
                (self.position - half).cmple(high).all() && (self.position + half).cmpge(low).all()
            }
            AreaShape::Cylinder {
                radius,
                half_height,
                capsule,
                rotation,
            } => {
                let end = if capsule { radius } else { 0.0 };
                let half = reach(rotation, Vec3::new(radius, half_height + end, radius));
                (self.position - half).cmple(high).all() && (self.position + half).cmpge(low).all()
            }
        }
    }
}

/// A detector with no recorded primitive (module docs on [`TriggerArea::radius`]): the provisional
/// constant.
pub const DEFAULT_TRIGGER_RADIUS: f32 = 1.5;

impl TriggerArea {
    /// A fresh area at `position`, armed, nothing registered.
    #[must_use]
    pub fn new(position: Vec3, radius: f32) -> Self {
        Self {
            target: None,
            players_only: false,
            custom: false,
            door: false,
            position,
            radius: if radius.is_finite() && radius > 0.0 {
                radius
            } else {
                DEFAULT_TRIGGER_RADIUS
            },
            shape: AreaShape::Sphere,
            activated: false,
            last_activator: None,
            registered: Vec::new(),
        }
    }
}

/// `point` entering a **normal-mode** area (`trigger-area-rules.md` section 2): `true` exactly
/// when this call is the one that activates it (first entry since spawn or the last
/// [`recharge`]) — a no-op (`false`) outside the radius, already activated, or a custom-mode area
/// (use [`touch_custom`] for those). `activator` is stored as [`TriggerArea::last_activator`]
/// regardless of whether the point is inside (the spec's own "last activator" is set on *every*
/// touch, step 1, before the flag test) — but with no activator identity to record for the
/// player (module docs), a caller passes `None` for the common case, so this only actually
/// changes anything when the point is inside.
pub fn enter_point(area: &mut TriggerArea, point: Vec3, activator: Option<EntityId>) -> bool {
    let inside = area.contains(point);
    enter(area, inside, activator)
}

/// [`enter_point`] once it is known whether the toucher is `inside`.
fn enter(area: &mut TriggerArea, inside: bool, activator: Option<EntityId>) -> bool {
    if area.custom || !inside {
        return false;
    }
    area.last_activator = activator;
    if area.activated {
        return false;
    }
    area.activated = true;
    true
}

/// `Recharge` (`trigger-area-rules.md` section 2): re-arms a normal-mode area (clears
/// [`TriggerArea::activated`]); does not touch the custom list ([`deactivate`] does that).
pub fn recharge(area: &mut TriggerArea) {
    area.activated = false;
}

/// `Deactivate`: clears the custom list and leaves the area dead (`activated = true`, so
/// [`enter_point`] stays a no-op) until a [`recharge`].
pub fn deactivate(area: &mut TriggerArea) {
    area.registered.clear();
    area.activated = true;
}

/// `RegisterCustomDetection` (`trigger-area-rules.md` section 2): adds `entity` to a custom area's
/// list if it is not already there; `false` (and does nothing) when the area is not in custom
/// mode or `entity` is already registered — matching the spec's own "called on a detector that is
/// not custom" refusal.
pub fn register_custom(area: &mut TriggerArea, entity: EntityId) -> bool {
    if !area.custom || area.registered.contains(&entity) {
        return false;
    }
    area.registered.push(entity);
    true
}

/// `UnregisterCustomDetection`: removes `entity` from a custom area's list; `false` if it was not
/// there (or the area is not in custom mode).
pub fn unregister_custom(area: &mut TriggerArea, entity: EntityId) -> bool {
    if !area.custom {
        return false;
    }
    let before = area.registered.len();
    area.registered.retain(|&e| e != entity);
    area.registered.len() != before
}

/// A registered entity touching a **custom-mode** area (`trigger-area-rules.md` section 2, step
/// 3): `true` (and removes it from the list — each registered entity fires once, "multi" across
/// the area as a whole) exactly when `toucher` was registered; `false` for an unregistered
/// toucher, a normal-mode area or one [`deactivate`]d and not [`recharge`]d since (always records [`TriggerArea::last_activator`] either way, like
/// [`enter_point`]).
pub fn touch_custom(area: &mut TriggerArea, toucher: EntityId) -> bool {
    // A deactivated area has no hull until it is recharged (T09-827): nothing touches it.
    if area.custom && area.activated {
        return false;
    }
    area.last_activator = Some(toucher);
    if !area.custom {
        return false;
    }
    let before = area.registered.len();
    area.registered.retain(|&e| e != toucher);
    area.registered.len() != before
}

/// What one [`TriggerRouter::think`] call did.
#[derive(Debug, Default)]
pub struct TriggerTickReport {
    /// How many normal-mode areas newly activated this call.
    pub newly_activated: usize,
    /// Every event the bus delivered this call, in delivery order (`GameplayWorld` classifies
    /// [`GameEvent::Trigger`] targets and counts [`GameEvent::Named`] names — module docs).
    pub delivered: Vec<GameEvent>,
}

/// The part of a tick a script clock still owes. The app's frames are of any length (7 ms at
/// 144 Hz is under half a tick), so a clock that rounded each of them to whole ticks stood
/// still on a fast screen and ran fast just under it.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct TickRemainder(f32);

impl TickRemainder {
    /// `tick` advanced by `dt` seconds at `tick_hz` ticks per second.
    pub(crate) fn advance(&mut self, tick: u64, dt: f32, tick_hz: u32) -> u64 {
        if !dt.is_finite() || dt <= 0.0 {
            return tick;
        }
        let exact = dt * tick_hz.max(1) as f32 + self.0;
        let whole = exact.round_ties_even().max(0.0);
        self.0 = (exact - whole).clamp(-0.5, 0.5);
        tick.saturating_add(whole as u64)
    }
}

/// The trigger areas of one level plus the event bus they (and any future sender) use
/// (module docs). Sim-safe: ordered maps only, no clock of its own — [`Self::think`] is given
/// `dt` and a fixed `tick_hz` every call and derives its own tick count from them exactly as
/// `main-loop.md` section 7's think queue would (`ss2_sim::due_tick_after`), so the same sequence
/// of calls always gives the same delivery order.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct TriggerRouter {
    areas: BTreeMap<EntityId, TriggerArea>,
    bus: EventBus<TriggerSink, GameEvent>,
    sink: TriggerSink,
    tick: u64,
    remainder: TickRemainder,
}

impl Clone for TriggerRouter {
    fn clone(&self) -> Self {
        let mut bus = self.bus.copy_without_subscribers();
        bus.subscribe("record", TriggerSink::record)
            .expect("a fresh bus has no subscriber of that name");
        Self {
            areas: self.areas.clone(),
            bus,
            sink: self.sink.clone(),
            tick: self.tick,
            remainder: self.remainder,
        }
    }
}

impl Default for TriggerRouter {
    fn default() -> Self {
        Self::new()
    }
}

impl TriggerRouter {
    /// An empty router at tick 0.
    #[must_use]
    pub fn new() -> Self {
        let mut bus = EventBus::new(BusConfig::default());
        bus.subscribe("record", TriggerSink::record)
            .expect("a fresh bus accepts its one subscriber");
        Self {
            areas: BTreeMap::new(),
            bus,
            sink: TriggerSink::default(),
            tick: 0,
            remainder: TickRemainder::default(),
        }
    }

    /// Add (or replace) the area spawned as `id`.
    pub fn add_area(&mut self, id: EntityId, area: TriggerArea) {
        self.areas.insert(id, area);
    }

    /// Take away the area spawned as `id`.
    pub(crate) fn remove_area(&mut self, id: EntityId) {
        self.areas.remove(&id);
    }

    /// The area spawned as `id`.
    #[must_use]
    pub fn area(&self, id: EntityId) -> Option<&TriggerArea> {
        self.areas.get(&id)
    }

    /// Move the area spawned as `id` to `position`, turned to `rotation` (a box or a cylinder turns; a
    /// sphere only moves): an area that a mover carries (T09-641). Nothing for an unknown id.
    pub fn place_area(&mut self, id: EntityId, position: Vec3, rotation: Quat) {
        let Some(area) = self.areas.get_mut(&id) else {
            return;
        };
        area.position = position;
        match &mut area.shape {
            AreaShape::Sphere => {}
            AreaShape::Box { rotation: r, .. } | AreaShape::Cylinder { rotation: r, .. } => {
                *r = rotation;
            }
        }
    }

    /// Every spawned area, by entity.
    pub fn areas(&self) -> impl Iterator<Item = (EntityId, &TriggerArea)> + '_ {
        self.areas.iter().map(|(&id, a)| (id, a))
    }

    /// How many areas are spawned.
    #[must_use]
    pub fn len(&self) -> usize {
        self.areas.len()
    }

    /// Whether none are.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.areas.is_empty()
    }

    /// [`recharge`] the area spawned as `id`; `false` if there is none.
    pub fn recharge(&mut self, id: EntityId) -> bool {
        let Some(area) = self.areas.get_mut(&id) else {
            return false;
        };
        recharge(area);
        true
    }

    /// [`deactivate`] the area spawned as `id`; `false` if there is none.
    pub fn deactivate(&mut self, id: EntityId) -> bool {
        let Some(area) = self.areas.get_mut(&id) else {
            return false;
        };
        deactivate(area);
        true
    }

    /// [`register_custom`] on the area spawned as `id`; `false` if there is none (or the area
    /// refuses, module docs on [`register_custom`]).
    pub fn register_custom(&mut self, id: EntityId, entity: EntityId) -> bool {
        self.areas
            .get_mut(&id)
            .is_some_and(|a| register_custom(a, entity))
    }

    /// [`unregister_custom`] on the area spawned as `id`.
    pub fn unregister_custom(&mut self, id: EntityId, entity: EntityId) -> bool {
        self.areas
            .get_mut(&id)
            .is_some_and(|a| unregister_custom(a, entity))
    }

    /// [`touch_custom`] on the area spawned as `id`, delivering a `"CustomDetection"`
    /// [`GameEvent::Named`] at once when it fires; returns whatever [`Self::drain`] (this same
    /// tick's clock) returns, so a caller sees the delivery right away without waiting for the
    /// next [`Self::think`].
    pub fn touch_custom(&mut self, id: EntityId, toucher: EntityId) -> TriggerTickReport {
        let fired = self
            .areas
            .get_mut(&id)
            .is_some_and(|a| touch_custom(a, toucher));
        if fired {
            self.bus.emit(
                // T09-070: on the detector (`event(Detector.CustomDetection)`), like `Activated`.
                GameEvent::Named {
                    name: "CustomDetection".to_string(),
                    object: Some(id),
                },
                Audience::Local,
            );
        }
        let mut report = self.drain();
        if fired {
            report.newly_activated = 0; // custom mode never counts towards `newly_activated`.
        }
        report
    }

    /// Schedule `event` for delivery `seconds` from now (`0.0`: this same [`Self::think`]/
    /// [`Self::drain`] call) at `tick_hz` ticks per second (`main-loop.md` section 7's
    /// `due = now + round(seconds * tick_hz)`, [`due_tick_after`]) — the general "delayed send"
    /// entry point, independent of any trigger area.
    pub fn send_after(&mut self, event: GameEvent, seconds: f32, tick_hz: u32) {
        let delay_ticks = due_tick_after(0, seconds.max(0.0), tick_hz);
        self.bus.emit_after(delay_ticks, event, Audience::Local);
    }

    /// Advance the clock by `dt` seconds at `tick_hz` ticks per second and deliver whatever is
    /// due, without touching any area (for a caller that only wants delayed generic sends
    /// drained, e.g. between two [`Self::think`] calls in a test).
    pub fn drain(&mut self) -> TriggerTickReport {
        self.bus.begin_tick(self.tick);
        self.bus.flush(&mut self.sink);
        TriggerTickReport {
            newly_activated: 0,
            delivered: std::mem::take(&mut self.sink.log),
        }
    }

    /// One tick: advance the clock by `dt` seconds at `tick_hz` ticks per second, test every
    /// normal-mode area's entry against every one of `touchers` — [`Toucher`]s, in
    /// the order given — and every custom-mode area against those registered with it
    /// (`"CustomDetection"`), skipping a non-player toucher entirely on a `players_only` area (module
    /// docs), raise `"Activated"` and a [`GameEvent::Trigger`] (with `source` the toucher that
    /// actually activated it) for each newly-activated one, then deliver everything due
    /// (including any delayed send scheduled earlier, module docs on determinism).
    pub fn think<T: Copy + Into<Toucher>>(
        &mut self,
        dt: f32,
        tick_hz: u32,
        touchers: &[T],
    ) -> TriggerTickReport {
        self.tick = self.remainder.advance(self.tick, dt, tick_hz);
        let mut newly_activated = 0;
        for (&id, area) in &mut self.areas {
            for &toucher in touchers {
                let toucher: Toucher = toucher.into();
                // T09-142: a custom-mode area is touched by the entities a script registered
                // with it, whatever `ep_bPlayersOnly` says, each once.
                if area.custom {
                    if area.registered.contains(&toucher.entity)
                        && area.touches(&toucher)
                        && touch_custom(area, toucher.entity)
                    {
                        self.bus.emit(
                            GameEvent::Named {
                                name: "CustomDetection".to_string(),
                                object: Some(id),
                            },
                            Audience::Local,
                        );
                    }
                    continue;
                }
                if area.players_only && !toucher.is_player {
                    continue;
                }
                // A door's hull is touched as long as something is in it: the door opens again
                // after it closed, and stays open while someone stands there (its auto-close
                // restarts). One touch per door and tick is enough.
                if area.door {
                    if area.touches(&toucher) {
                        area.last_activator = Some(toucher.entity);
                        if let Some(target) = area.target {
                            self.bus.emit(
                                GameEvent::Trigger {
                                    target,
                                    source: Some(toucher.entity),
                                },
                                Audience::Local,
                            );
                        }
                        break;
                    }
                    continue;
                }
                let inside = area.touches(&toucher);
                let toucher = toucher.entity;
                if enter(area, inside, Some(toucher)) {
                    newly_activated += 1;
                    if let Some(target) = area.target {
                        self.bus.emit(
                            GameEvent::Trigger {
                                target,
                                source: Some(toucher),
                            },
                            Audience::Local,
                        );
                    }
                    // T09-070: the event is on the detector itself (`event(Detector.Activated)`).
                    self.bus.emit(
                        GameEvent::Named {
                            name: "Activated".to_string(),
                            object: Some(id),
                        },
                        Audience::Local,
                    );
                }
            }
        }
        let mut report = self.drain();
        report.newly_activated = newly_activated;
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eid(i: u32) -> EntityId {
        EntityId::new(i, 0)
    }

    #[test]
    fn a_custom_area_detects_a_registered_toucher_that_walks_in_once() {
        let mut router = TriggerRouter::new();
        let mut area = TriggerArea::new(Vec3::ZERO, 2.0);
        area.custom = true;
        area.players_only = true;
        router.add_area(eid(9), area);
        let named = |report: &TriggerTickReport| {
            report
                .delivered
                .iter()
                .filter(|e| matches!(e, GameEvent::Named { name, .. } if name == "CustomDetection"))
                .count()
        };
        let inside = [(eid(1), Vec3::ZERO, false)];
        assert_eq!(named(&router.think(0.1, 60, &inside)), 0, "not registered");
        router.register_custom(eid(9), eid(1));
        let outside = [(eid(1), Vec3::new(9.0, 0.0, 0.0), false)];
        assert_eq!(named(&router.think(0.1, 60, &outside)), 0);
        assert_eq!(named(&router.think(0.1, 60, &inside)), 1);
        assert_eq!(named(&router.think(0.1, 60, &inside)), 0, "removed");
        assert_eq!(router.area(eid(9)).unwrap().last_activator, Some(eid(1)));
    }

    #[test]
    fn a_puppet_enters_an_area_with_its_hull_not_only_its_feet() {
        // A ball of 1 m round a point 2.5 m up.
        let mut area = TriggerArea::new(Vec3::new(0.0, 2.5, 0.0), 1.0);
        let hull = crate::hull::Hull {
            radius: 0.5,
            bottom: 0.0,
            top: 2.0,
            reach: 0.5,
        };
        assert!(!area.contains(Vec3::ZERO));
        assert!(area.touches(&Toucher::puppet(eid(1), &hull, Vec3::ZERO)));
        assert!(!area.touches(&Toucher::puppet(eid(1), &hull, Vec3::new(2.0, 0.0, 0.0))));
        // A hull wider than tall reaches sideways by its radius.
        let wide = crate::hull::Hull {
            radius: 1.4,
            bottom: 0.0,
            top: 2.0,
            reach: 1.4,
        };
        area = TriggerArea::new(Vec3::new(2.3, 1.0, 0.0), 1.0);
        assert!(area.touches(&Toucher::puppet(eid(1), &wide, Vec3::ZERO)));
    }

    #[test]
    fn a_hull_touches_a_turned_volume_and_not_the_box_round_it() {
        // A slab 4 m long and 0.4 m thick, turned by an eighth: from (-1.4, 1.4) to (1.4, -1.4).
        let mut slab = TriggerArea::new(Vec3::ZERO, 3.0);
        slab.shape = AreaShape::Box {
            half_extents: Vec3::new(2.0, 1.0, 0.2),
            rotation: Quat::from_rotation_y(std::f32::consts::FRAC_PI_4),
        };
        let along = Vec3::new(1.2, 0.0, -1.2);
        let beside = Vec3::new(1.2, 0.0, 1.2);
        let turned = Quat::from_rotation_z(0.3);
        let half_extents = Vec3::splat(0.3);
        for shape in [
            Shape::Sphere { radius: 0.3 },
            Shape::Box { half_extents },
            Shape::TurnedBox {
                half_extents,
                rotation: turned,
            },
            Shape::Cylinder {
                half_height: 0.3,
                radius: 0.3,
                rotation: turned,
            },
        ] {
            let bounds = shape.bounds_at(beside);
            assert!(slab.touches_box(bounds.min, bounds.max));
            assert!(!slab.touches_shape(&shape, beside), "{shape:?}");
            assert!(slab.touches_shape(&shape, along), "{shape:?}");
        }
    }

    // ---- pure trigger-area logic -----------------------------------------------------------

    #[test]
    fn normal_mode_is_once_until_recharged() {
        let mut area = TriggerArea::new(Vec3::ZERO, 2.0);
        assert!(enter_point(&mut area, Vec3::new(1.0, 0.0, 0.0), None));
        assert!(area.activated);
        // Staying inside (or re-entering) does nothing more until recharged.
        assert!(!enter_point(&mut area, Vec3::new(1.0, 0.0, 0.0), None));
        assert!(!enter_point(&mut area, Vec3::ZERO, None));
        recharge(&mut area);
        assert!(!area.activated);
        assert!(enter_point(&mut area, Vec3::ZERO, None));
    }

    #[test]
    fn a_primitive_s_sizes_are_full_sizes_and_a_box_turns_with_its_area() {
        // A sphere stores its diameter.
        let (shape, r) = AreaShape::from_primitive(0, [4.0, 0.0, 0.0], Quat::IDENTITY).unwrap();
        assert_eq!((shape, r), (AreaShape::Sphere, 2.0));
        // A box 10 wide, 2 high, 4 deep: half-extents 5, 1, 2.
        let mut area = TriggerArea::new(Vec3::ZERO, 1.0);
        (area.shape, area.radius) =
            AreaShape::from_primitive(1, [10.0, 2.0, 4.0], Quat::IDENTITY).unwrap();
        assert!(area.contains(Vec3::new(4.9, 0.0, 0.0)));
        assert!(!area.contains(Vec3::new(5.1, 0.0, 0.0)));
        assert!(
            !area.contains(Vec3::new(0.0, 0.0, 2.1)),
            "the depth is 4, not 10"
        );
        // Turned a quarter around y, its width lies along z.
        (area.shape, area.radius) = AreaShape::from_primitive(
            1,
            [10.0, 2.0, 4.0],
            Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
        )
        .unwrap();
        assert!(area.contains(Vec3::new(0.0, 0.0, 4.9)));
        assert!(!area.contains(Vec3::new(4.9, 0.0, 0.0)));
        // A cylinder 6 across and 2 high; a capsule of the same sizes reaches 3 past its ends.
        (area.shape, area.radius) =
            AreaShape::from_primitive(3, [6.0, 2.0, 0.0], Quat::IDENTITY).unwrap();
        assert!(area.contains(Vec3::new(2.9, 0.9, 0.0)));
        assert!(!area.contains(Vec3::new(0.0, 1.5, 0.0)));
        (area.shape, area.radius) =
            AreaShape::from_primitive(2, [6.0, 2.0, 0.0], Quat::IDENTITY).unwrap();
        assert!(area.contains(Vec3::new(0.0, 3.9, 0.0)));
        assert!(!area.contains(Vec3::new(0.0, 4.1, 0.0)));
        assert!(
            AreaShape::from_primitive(1, [1.0, 0.0, 1.0], Quat::IDENTITY).is_none(),
            "a flat box is no volume"
        );
    }

    #[test]
    fn a_player_s_hull_enters_what_its_feet_do_not() {
        let player =
            |x: f32| Toucher::player(eid(0), &PlayerHull::standing(Vec3::new(x, 0.0, 0.0)));
        // A box 2 m wide and 1 m high whose lowest face is 1.5 m above the ground.
        let mut area = TriggerArea::new(Vec3::new(0.0, 2.0, 0.0), 1.0);
        (area.shape, area.radius) =
            AreaShape::from_primitive(1, [2.0, 1.0, 2.0], Quat::IDENTITY).unwrap();
        assert!(!area.contains(Vec3::ZERO));
        assert!(area.touches(&player(0.0)), "walked under");
        // The body's 0.45 m radius beside its face, no more.
        assert!(area.touches(&player(1.44)));
        assert!(!area.touches(&player(1.46)));
        // Above the head (1.98 m) nothing.
        area.position.y = 2.8;
        assert!(!area.touches(&player(0.0)));
        // A ball and a capsule on the ground beside the player.
        for kind in [0, 2, 3] {
            let mut area = TriggerArea::new(Vec3::new(0.0, 1.0, 0.0), 1.0);
            (area.shape, area.radius) =
                AreaShape::from_primitive(kind, [2.0, 2.0, 0.0], Quat::IDENTITY).unwrap();
            assert!(area.touches(&player(1.44)), "{kind}");
            assert!(!area.touches(&player(1.46)), "{kind}");
        }
        // A point toucher (a puppet) is still its one point.
        let mut area = TriggerArea::new(Vec3::ZERO, 1.0);
        assert!(area.touches(&Toucher::point(eid(1), Vec3::new(0.9, 0.0, 0.0), false)));
        assert!(!area.touches(&Toucher::point(eid(1), Vec3::new(1.1, 0.0, 0.0), false)));
        area.custom = true;
        assert!(!enter_point(&mut area, Vec3::ZERO, None));
    }

    #[test]
    fn outside_the_radius_does_nothing() {
        let mut area = TriggerArea::new(Vec3::ZERO, 1.0);
        assert!(!enter_point(&mut area, Vec3::new(5.0, 0.0, 0.0), None));
        assert!(!area.activated);
    }

    /// T09-827: registering does not bring a deactivated custom area back; only `Recharge` does.
    #[test]
    fn a_deactivated_custom_area_detects_only_after_recharge() {
        let mut area = TriggerArea::new(Vec3::ZERO, 2.0);
        area.custom = true;
        deactivate(&mut area);
        assert!(register_custom(&mut area, eid(1)));
        assert!(!touch_custom(&mut area, eid(1)));
        recharge(&mut area);
        assert!(touch_custom(&mut area, eid(1)));
    }

    #[test]
    fn custom_mode_is_multi_per_registered_entity() {
        let mut area = TriggerArea::new(Vec3::ZERO, 2.0);
        area.custom = true;
        // Inert until a script registers entities (trigger-area-rules.md's own rule).
        assert!(!touch_custom(&mut area, eid(1)));
        assert!(register_custom(&mut area, eid(1)));
        assert!(register_custom(&mut area, eid(2)));
        assert!(!register_custom(&mut area, eid(1)), "already registered");
        // enter_point never fires a custom-mode area (it uses a different protocol).
        assert!(!enter_point(&mut area, Vec3::ZERO, None));
        assert!(touch_custom(&mut area, eid(1)));
        assert_eq!(area.registered, vec![eid(2)]);
        assert!(!touch_custom(&mut area, eid(1)), "removed, so inert again");
        assert!(
            touch_custom(&mut area, eid(2)),
            "a second, different entity still fires"
        );
        assert!(area.registered.is_empty());
    }

    #[test]
    fn deactivate_clears_the_list_and_stays_dead_until_recharged() {
        let mut area = TriggerArea::new(Vec3::ZERO, 2.0);
        area.custom = true;
        register_custom(&mut area, eid(1));
        deactivate(&mut area);
        assert!(area.registered.is_empty());
        area.custom = false;
        assert!(
            !enter_point(&mut area, Vec3::ZERO, None),
            "dead until recharge"
        );
        recharge(&mut area);
        assert!(enter_point(&mut area, Vec3::ZERO, None));
    }

    // ---- the router: delivery, delays, FIFO ties, determinism -------------------------------

    #[test]
    fn entering_a_normal_area_with_a_target_delivers_a_trigger_and_an_activated_event() {
        let mut router = TriggerRouter::new();
        let mut area = TriggerArea::new(Vec3::ZERO, 2.0);
        area.target = Some(eid(9));
        router.add_area(eid(1), area);
        let touchers = [(eid(42), Vec3::ZERO, true)];
        let report = router.think(0.016, 60, &touchers);
        assert_eq!(report.newly_activated, 1);
        assert_eq!(
            report.delivered,
            vec![
                GameEvent::Trigger {
                    target: eid(9),
                    source: Some(eid(42))
                },
                GameEvent::Named {
                    name: "Activated".to_string(),
                    object: Some(eid(1))
                },
            ]
        );
        // Staying inside never fires again (once, until recharge).
        let again = router.think(0.016, 60, &touchers);
        assert_eq!(again.newly_activated, 0);
        assert!(again.delivered.is_empty());
    }

    #[test]
    fn players_only_ignores_a_puppet_but_not_the_player() {
        let mut router = TriggerRouter::new();
        let mut area = TriggerArea::new(Vec3::ZERO, 2.0);
        area.players_only = true;
        router.add_area(eid(1), area);
        // A puppet (not a player) touching a `players_only` area does nothing at all — not even
        // `last_activator` (`trigger-area-rules.md`'s own "the hull never collides with it").
        let puppet_only = [(eid(7), Vec3::ZERO, false)];
        let report = router.think(0.016, 60, &puppet_only);
        assert_eq!(report.newly_activated, 0);
        assert!(router.area(eid(1)).unwrap().last_activator.is_none());
        // The player still activates it.
        let player_only = [(eid(42), Vec3::ZERO, true)];
        let report = router.think(0.016, 60, &player_only);
        assert_eq!(report.newly_activated, 1);
        assert_eq!(router.area(eid(1)).unwrap().last_activator, Some(eid(42)));
    }

    #[test]
    fn a_puppet_activates_a_non_players_only_area() {
        let mut router = TriggerRouter::new();
        let area = TriggerArea::new(Vec3::ZERO, 2.0);
        router.add_area(eid(1), area);
        let touchers = [(eid(7), Vec3::ZERO, false)];
        let report = router.think(0.016, 60, &touchers);
        assert_eq!(report.newly_activated, 1);
        assert_eq!(router.area(eid(1)).unwrap().last_activator, Some(eid(7)));
    }

    /// A door's hull (`TriggerArea::door`) touches its door on every tick something is in it,
    /// never latches and raises no `Activated`; two touchers in one tick touch it once.
    #[test]
    fn a_door_area_touches_its_door_every_tick_without_a_latch() {
        let mut router = TriggerRouter::new();
        let mut area = TriggerArea::new(Vec3::ZERO, 2.0);
        area.door = true;
        area.target = Some(eid(5));
        router.add_area(eid(1), area);
        let touches = |report: &TriggerTickReport| {
            report
                .delivered
                .iter()
                .filter(|e| matches!(e, GameEvent::Trigger { target, .. } if *target == eid(5)))
                .count()
        };
        let inside = [(eid(7), Vec3::ZERO, false), (eid(8), Vec3::ZERO, false)];
        for _ in 0..3 {
            let report = router.think(0.016, 60, &inside);
            assert_eq!(touches(&report), 1);
            assert_eq!(report.newly_activated, 0);
            assert!(
                !report
                    .delivered
                    .iter()
                    .any(|e| matches!(e, GameEvent::Named { .. })),
                "a door's hull raises no Activated"
            );
        }
        let away = [(eid(7), Vec3::new(10.0, 0.0, 0.0), false)];
        assert_eq!(touches(&router.think(0.016, 60, &away)), 0);
        assert_eq!(
            touches(&router.think(0.016, 60, &inside)),
            1,
            "touched again"
        );
        assert!(!router.area(eid(1)).unwrap().activated);
    }

    #[test]
    fn a_delayed_send_fires_on_the_right_tick_not_before() {
        let mut router = TriggerRouter::new();
        router.send_after(
            GameEvent::Named {
                name: "Later".to_string(),
                object: None,
            },
            0.5,
            60,
        );
        // 0.5 s at 60 Hz is 30 ticks; each 0.1 s call advances the clock by 6 ticks (0.1 * 60), so
        // the first 4 calls (24 ticks) must not deliver it early.
        let far = [(eid(42), Vec3::new(1000.0, 0.0, 0.0), true)];
        for _ in 0..4 {
            assert!(router.think(0.1, 60, &far).delivered.is_empty());
        }
        // The fifth 0.1 s step reaches exactly 30 ticks (5 * 6 = 30 >= 30): due now, not before.
        let report = router.think(0.1, 60, &far);
        assert_eq!(
            report.delivered,
            vec![GameEvent::Named {
                name: "Later".to_string(),
                object: None
            }]
        );
    }

    #[test]
    fn same_tick_sends_are_delivered_in_scheduling_order_fifo() {
        let mut router = TriggerRouter::new();
        // Both due at the same tick (0): FIFO on ties, like `ss2_sim::ThinkQueue`.
        router.send_after(
            GameEvent::Named {
                name: "first".to_string(),
                object: None,
            },
            0.0,
            60,
        );
        router.send_after(
            GameEvent::Named {
                name: "second".to_string(),
                object: None,
            },
            0.0,
            60,
        );
        let report = router.drain();
        assert_eq!(
            report.delivered,
            vec![
                GameEvent::Named {
                    name: "first".to_string(),
                    object: None
                },
                GameEvent::Named {
                    name: "second".to_string(),
                    object: None
                },
            ]
        );
    }

    #[test]
    fn the_same_sequence_of_calls_always_gives_the_same_delivery_order() {
        fn run() -> Vec<GameEvent> {
            let mut router = TriggerRouter::new();
            let mut a = TriggerArea::new(Vec3::ZERO, 1.0);
            a.target = Some(eid(5));
            router.add_area(eid(1), a);
            router.send_after(
                GameEvent::Named {
                    name: "delayed".to_string(),
                    object: None,
                },
                0.2,
                60,
            );
            let touchers = [(eid(42), Vec3::ZERO, true)];
            let mut all = Vec::new();
            for _ in 0..30 {
                all.extend(router.think(1.0 / 60.0, 60, &touchers).delivered);
            }
            all
        }
        assert_eq!(run(), run());
    }
}
