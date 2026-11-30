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
//! capsule, turned with the detector), tested against the toucher's position.

use std::collections::BTreeMap;

use ss2_core::math::{Quat, Vec3};
use ss2_sim::{Audience, BusConfig, EntityId, EventBus, due_tick_after};

/// The gameplay event vocabulary this slice delivers (module docs).
#[derive(Clone, Debug, PartialEq)]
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
#[derive(Default)]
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
#[derive(Clone, Debug, PartialEq)]
pub struct TriggerArea {
    /// `ep_hepTarget` (`CDetectorAreaProperties.2`): the entity to notify on entry, if any (3 of
    /// 1,077 detectors in the retail data have one).
    pub target: Option<EntityId>,
    /// `ep_bPlayersOnly` (`.3`): module docs on the current activator-filter limitation.
    pub players_only: bool,
    /// `ep_bCustomEventDetectorArea`: normal (one-shot until [`recharge`]) vs custom (per-entity
    /// registration, module docs).
    pub custom: bool,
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
#[derive(Clone, Copy, Debug, PartialEq)]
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

/// A detector with no recorded primitive (module docs on [`TriggerArea::radius`]): the provisional
/// constant, matching the magnitude of this crate's other stand-in trigger radii
/// (`crate::entities::LEVEL_EXIT_RADIUS`, `crate::items::ITEM_PICKUP_RADIUS`).
pub const DEFAULT_TRIGGER_RADIUS: f32 = 1.5;

impl TriggerArea {
    /// A fresh area at `position`, armed, nothing registered.
    #[must_use]
    pub fn new(position: Vec3, radius: f32) -> Self {
        Self {
            target: None,
            players_only: false,
            custom: false,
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
    if area.custom || !area.contains(point) {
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
/// toucher or a normal-mode area (always records [`TriggerArea::last_activator`] either way, like
/// [`enter_point`]).
pub fn touch_custom(area: &mut TriggerArea, toucher: EntityId) -> bool {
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

/// The trigger areas of one level plus the event bus they (and any future sender) use
/// (module docs). Sim-safe: ordered maps only, no clock of its own — [`Self::think`] is given
/// `dt` and a fixed `tick_hz` every call and derives its own tick count from them exactly as
/// `main-loop.md` section 7's think queue would (`ss2_sim::due_tick_after`), so the same sequence
/// of calls always gives the same delivery order.
pub struct TriggerRouter {
    areas: BTreeMap<EntityId, TriggerArea>,
    bus: EventBus<TriggerSink, GameEvent>,
    sink: TriggerSink,
    tick: u64,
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
        }
    }

    /// Add (or replace) the area spawned as `id`.
    pub fn add_area(&mut self, id: EntityId, area: TriggerArea) {
        self.areas.insert(id, area);
    }

    /// The area spawned as `id`.
    #[must_use]
    pub fn area(&self, id: EntityId) -> Option<&TriggerArea> {
        self.areas.get(&id)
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
    /// normal-mode area's entry against every one of `touchers` — `(id, point, is_player)`, in
    /// the order given — skipping a non-player toucher entirely on a `players_only` area (module
    /// docs), raise `"Activated"` and a [`GameEvent::Trigger`] (with `source` the toucher that
    /// actually activated it) for each newly-activated one, then deliver everything due
    /// (including any delayed send scheduled earlier, module docs on determinism).
    pub fn think(
        &mut self,
        dt: f32,
        tick_hz: u32,
        touchers: &[(EntityId, Vec3, bool)],
    ) -> TriggerTickReport {
        self.tick = due_tick_after(self.tick, dt.max(0.0), tick_hz.max(1));
        let mut newly_activated = 0;
        for (&id, area) in &mut self.areas {
            for &(toucher, point, is_player) in touchers {
                if area.players_only && !is_player {
                    continue;
                }
                if enter_point(area, point, Some(toucher)) {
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
    fn outside_the_radius_does_nothing() {
        let mut area = TriggerArea::new(Vec3::ZERO, 1.0);
        assert!(!enter_point(&mut area, Vec3::new(5.0, 0.0, 0.0), None));
        assert!(!area.activated);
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
