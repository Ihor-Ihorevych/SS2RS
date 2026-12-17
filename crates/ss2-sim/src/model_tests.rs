//! Tests of the entity model (`model.rs`).

use std::collections::BTreeMap;
use std::f32::consts::FRAC_1_SQRT_2;
use std::sync::{Arc, Mutex};

use crate::entity::EntityId;
use crate::model::{Behavior, ClassError, ClassSpec, Classes, EntityModel, Transform};
use crate::record::{MemberKey, Record, RecordValue};
use crate::reflect::{ClassDesc, PropertyDesc, PropertyType, PropertyValue};
use crate::schedule::{Schedule, TickContext};
use crate::world::World;

type Hook = Arc<dyn Fn(EntityId, &mut EntityModel, u32) + Send + Sync>;

/// A shared log of callbacks and hooks that run on a given (label, callback).
#[derive(Clone, Default)]
struct Rig {
    log: Arc<Mutex<Vec<String>>>,
    hooks: Arc<Mutex<BTreeMap<(String, &'static str), Hook>>>,
}

impl Rig {
    fn on(
        &self,
        label: &str,
        event: &'static str,
        f: impl Fn(EntityId, &mut EntityModel, u32) + Send + Sync + 'static,
    ) {
        self.hooks
            .lock()
            .unwrap()
            .insert((label.to_string(), event), Arc::new(f));
    }

    fn hit(&self, event: &'static str, me: EntityId, m: &mut EntityModel, state: u32) {
        let label = match m.get(me, "label") {
            Ok(PropertyValue::Text(t)) => t,
            _ => "?".to_string(),
        };
        let entry = if event == "think" {
            format!("{event}:{label}:{state}")
        } else {
            format!("{event}:{label}")
        };
        self.log.lock().unwrap().push(entry);
        let hook = self.hooks.lock().unwrap().get(&(label, event)).cloned();
        if let Some(h) = hook {
            h(me, m, state);
        }
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.log.lock().unwrap())
    }
}

struct Probe(Rig);

impl Behavior for Probe {
    fn init(&mut self, me: EntityId, m: &mut EntityModel) {
        self.0.hit("init", me, m, 0);
    }
    fn step(&mut self, me: EntityId, m: &mut EntityModel) {
        self.0.hit("step", me, m, 0);
    }
    fn think(&mut self, me: EntityId, m: &mut EntityModel, state: u32) {
        self.0.hit("think", me, m, state);
    }
    fn destroy(&mut self, me: EntityId, m: &mut EntityModel) {
        self.0.hit("destroy", me, m, 0);
    }
}

fn model(rig: &Rig) -> EntityModel {
    let mut classes = Classes::new();
    let r = rig.clone();
    let thing = classes
        .register(
            ClassSpec::new(
                ClassDesc::new("Thing")
                    .property(PropertyDesc::new("label", PropertyType::Text))
                    .property(
                        PropertyDesc::new("health", PropertyType::F32)
                            .default_value(PropertyValue::F32(100.0)),
                    )
                    .property(PropertyDesc::new("target", PropertyType::Entity)),
            )
            .bind("label", MemberKey::named("CEntityProperties", "4"))
            .bind("health", MemberKey::named("SThingProperties", "ep_fHealth"))
            .bind("target", MemberKey::any("ep_penTarget"))
            .behavior(move |_| Box::new(Probe(r.clone()))),
        )
        .unwrap();
    // Inherits the bindings and the behaviour; overrides `health` by position.
    classes
        .register(
            ClassSpec::new(
                ClassDesc::new("Boss")
                    .extends(thing)
                    .property(PropertyDesc::new("glow", PropertyType::Vec3)),
            )
            .bind("health", MemberKey::at("SBossProperties", 1))
            .bind("glow", MemberKey::named("SBossProperties", "21")),
        )
        .unwrap();
    classes
        .register(ClassSpec::new(
            ClassDesc::new("Inert").property(PropertyDesc::new("label", PropertyType::Text)),
        ))
        .unwrap();
    EntityModel::simple(classes, 60)
}

fn spawn(m: &mut EntityModel, label: &str, parent: Option<EntityId>) -> EntityId {
    let class = m.class_id("Thing").unwrap();
    let id = m.spawn(class, parent).unwrap();
    m.set(id, "label", PropertyValue::Text(label.into()))
        .unwrap();
    id
}

fn ctx(tick: u64) -> TickContext {
    TickContext { tick, tick_hz: 60 }
}

#[test]
fn lifecycle_order_within_a_tick() {
    let rig = Rig::default();
    let mut m = model(&rig);
    let a = spawn(&mut m, "a", None);
    spawn(&mut m, "b", None);
    // a's init spawns c (initialised in the same loop, after b) and asks for a think at once.
    rig.on("a", "init", move |me, m, _| {
        spawn(m, "c", None);
        m.think_after(me, 0.0, 7).unwrap();
    });
    assert!(rig.take().is_empty(), "nothing runs at spawn");
    m.tick(&ctx(0));
    assert_eq!(
        rig.take(),
        [
            "init:a",
            "init:b",
            "init:c",
            "step:a",
            "step:b",
            "step:c",
            "think:a:7"
        ]
    );
    // An entity spawned during a step is initialised at the start of the next tick.
    rig.on("b", "step", |_, m, _| {
        if m.current_tick() == 1 {
            spawn(m, "d", None);
        }
    });
    m.tick(&ctx(1));
    assert_eq!(rig.take(), ["step:a", "step:b", "step:c"]);
    m.tick(&ctx(2));
    assert_eq!(
        rig.take(),
        ["init:d", "step:a", "step:b", "step:c", "step:d"]
    );
    assert_eq!(m.entities().len(), 4);
    assert!(m.is_alive(a));
}

#[test]
fn destroy_is_deferred_to_the_end_of_the_tick() {
    let rig = Rig::default();
    let mut m = model(&rig);
    let a = spawn(&mut m, "a", None);
    let b = spawn(&mut m, "b", None);
    let c = spawn(&mut m, "c", None);
    m.tick(&ctx(0));
    rig.take();
    m.think_at(b, 1, 1).unwrap();
    m.think_at(c, 1, 2).unwrap();
    // a destroys b during its step: b stays alive (readable) until the end of the tick, but is no
    // longer stepped or thought.
    rig.on("a", "step", move |_, m, _| {
        m.destroy(b).unwrap();
        m.destroy(b).unwrap(); // twice is harmless
        assert!(m.is_alive(b) && m.is_doomed(b));
        assert_eq!(m.get(b, "health").unwrap(), PropertyValue::F32(100.0));
    });
    m.tick(&ctx(1));
    assert_eq!(rig.take(), ["step:a", "step:c", "think:c:2", "destroy:b"]);
    assert!(!m.is_alive(b));
    assert!(m.is_alive(a) && m.is_alive(c));
    assert_eq!(m.entities(), vec![a, c]);
    assert_eq!(m.world().len(), 2);
    // A handle to the dead entity is refused, and its slot's next tenant is a different handle.
    assert!(m.destroy(b).is_err());
    let e = spawn(&mut m, "e", None);
    assert_eq!(e.index(), b.index());
    assert_ne!(e, b);
}

#[test]
fn an_entity_destroyed_before_its_init_never_inits_or_destroys() {
    let rig = Rig::default();
    let mut m = model(&rig);
    let a = spawn(&mut m, "a", None);
    m.destroy(a).unwrap();
    m.tick(&ctx(0));
    assert!(rig.take().is_empty());
    assert!(!m.is_alive(a));
}

#[test]
fn destroying_a_parent_destroys_its_children_deepest_first() {
    let rig = Rig::default();
    let mut m = model(&rig);
    let p = spawn(&mut m, "p", None);
    let c1 = spawn(&mut m, "c1", Some(p));
    let g = spawn(&mut m, "g", Some(c1));
    let c2 = spawn(&mut m, "c2", Some(p));
    let other = spawn(&mut m, "other", None);
    // A destroy callback may destroy more; that is carried out in the same flush.
    rig.on("g", "destroy", move |_, m, _| m.destroy(other).unwrap());
    m.tick(&ctx(0));
    rig.take();
    m.think_at(c2, 5, 0).unwrap();
    m.destroy(p).unwrap();
    assert_eq!(m.flush_destroyed(), 5);
    assert_eq!(
        rig.take(),
        [
            "destroy:g",
            "destroy:c2",
            "destroy:c1",
            "destroy:p",
            "destroy:other"
        ]
    );
    for e in [p, c1, g, c2, other] {
        assert!(!m.is_alive(e));
    }
    assert_eq!(
        m.pending_think(c2),
        None,
        "a dead entity's think is dropped"
    );
    assert!(m.world().is_empty());
}

fn close(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3)
}

#[test]
fn parent_and_child_transforms() {
    let rig = Rig::default();
    let mut m = model(&rig);
    // The worked example of wld-root.md: an aspect at (22.4866, 0, 30.4261) turned -90° about y,
    // its child at local (0, 0, -2.5) is at world (24.9866, 0, 30.4261).
    let p = spawn(&mut m, "p", None);
    let parent_place = Transform::new(
        [0.0, -FRAC_1_SQRT_2, 0.0, FRAC_1_SQRT_2],
        [22.4866, 0.0, 30.4261],
    );
    m.set_local_transform(p, parent_place).unwrap();
    let c = spawn(&mut m, "c", Some(p));
    m.set_local_transform(
        c,
        Transform::new([-FRAC_1_SQRT_2, 0.0, 0.0, FRAC_1_SQRT_2], [0.0, 0.0, -2.5]),
    )
    .unwrap();
    let w = m.world_transform(c).unwrap();
    assert!(close(w.translation, [24.9866, 0.0, 30.4261]), "{w:?}");

    // Moving the parent moves the child.
    m.set_local_transform(p, Transform::from_translation([1.0, 2.0, 3.0]))
        .unwrap();
    assert!(close(
        m.world_transform(c).unwrap().translation,
        [1.0, 2.0, 0.5]
    ));

    // Detach keeping the world placement: the child stays where it is.
    let before = m.world_transform(c).unwrap();
    m.attach(c, None, true).unwrap();
    assert_eq!(m.parent_of(c).unwrap(), None);
    assert!(close(
        m.world_transform(c).unwrap().translation,
        before.translation
    ));
    // Attach without keeping it: the local transform is kept, so the child moves with the parent.
    m.attach(c, Some(p), false).unwrap();
    assert!(close(
        m.world_transform(c).unwrap().translation,
        [2.0, 4.0, 3.5]
    ));
    // Attach keeping it, under a turned parent.
    m.set_local_transform(p, parent_place).unwrap();
    let g = spawn(&mut m, "g", None);
    m.set_world_transform(g, Transform::from_translation([5.0, 6.0, 7.0]))
        .unwrap();
    m.attach(g, Some(c), true).unwrap();
    assert!(close(
        m.world_transform(g).unwrap().translation,
        [5.0, 6.0, 7.0]
    ));
    // set_world_transform under a parent and the inverse round trip.
    m.set_world_transform(g, Transform::from_translation([-1.0, 0.0, 9.0]))
        .unwrap();
    assert!(close(
        m.world_transform(g).unwrap().translation,
        [-1.0, 0.0, 9.0]
    ));
    let t = m.world_transform(c).unwrap();
    let id = t.mul(&t.inverse());
    assert!(close(id.translation, [0.0; 3]));
    assert!(close(id.apply([1.0, 2.0, 3.0]), [1.0, 2.0, 3.0]));
    // Cycles are refused.
    assert!(m.attach(p, Some(g), true).is_err());
}

#[test]
fn think_ties_run_in_scheduling_order_and_same_tick_re_arms_append() {
    let rig = Rig::default();
    let mut m = model(&rig);
    let a = spawn(&mut m, "a", None);
    let b = spawn(&mut m, "b", None);
    let c = spawn(&mut m, "c", None);
    m.tick(&ctx(0));
    rig.take();
    for e in [a, b, c] {
        m.set(e, "health", PropertyValue::F32(0.0)).unwrap();
    }
    // Scheduled c, a, b for tick 10 (by seconds from tick 0: 10/60 s).
    m.think_after(c, 10.0 / 60.0, 1).unwrap();
    m.think_after(a, 10.0 / 60.0, 1).unwrap();
    m.think_at(b, 10, 1).unwrap();
    assert_eq!(m.pending_think(a), Some((10, 1)));
    // a re-arms itself for the same tick once: it goes after b, still in this drain.
    rig.on("a", "think", |me, m, state| {
        if state == 1 {
            m.think_after(me, 0.0, 2).unwrap();
        }
    });
    for t in 1..10 {
        m.tick(&ctx(t));
    }
    let early: Vec<String> = rig
        .take()
        .into_iter()
        .filter(|e| e.starts_with("think"))
        .collect();
    assert!(early.is_empty(), "never early: {early:?}");
    m.tick(&ctx(10));
    let thinks: Vec<String> = rig
        .take()
        .into_iter()
        .filter(|e| e.starts_with("think"))
        .collect();
    assert_eq!(thinks, ["think:c:1", "think:a:1", "think:b:1", "think:a:2"]);
}

#[test]
fn the_systems_run_in_a_schedule() {
    let rig = Rig::default();
    let mut sched: Schedule<EntityModel> = Schedule::new();
    EntityModel::register_systems(&mut sched).unwrap();
    let order: Vec<String> = sched.order().iter().map(|(_, n)| n.to_string()).collect();
    assert_eq!(
        order,
        ["entities.step", "entities.think", "entities.destroy"]
    );
    let mut m = model(&rig);
    let a = spawn(&mut m, "a", None);
    rig.on("a", "init", |me, m, _| {
        m.think_after(me, 2.0 / 60.0, 3).unwrap()
    });
    rig.on("a", "think", |me, m, _| m.destroy(me).unwrap());
    for t in 0..3 {
        sched.run(&mut m, &ctx(t));
    }
    assert_eq!(
        rig.take(),
        [
            "init:a",
            "step:a",
            "step:a",
            "step:a",
            "think:a:3",
            "destroy:a"
        ]
    );
    assert!(!m.is_alive(a));
}

/// An entity, its number of children and the bits of its world translation.
type Observed = (EntityId, u32, [u32; 3]);

/// A scripted mix of spawns, parents, thinks and destroys; returns everything observable.
fn scenario() -> (Vec<String>, Vec<Observed>) {
    let rig = Rig::default();
    let mut m = model(&rig);
    let mut seed: u32 = 12345;
    let mut next = move || {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        seed >> 8
    };
    let mut live: Vec<EntityId> = Vec::new();
    for t in 0..200u64 {
        for _ in 0..(next() % 4) {
            let parent =
                (!live.is_empty() && next() % 3 == 0).then(|| live[(next() as usize) % live.len()]);
            let e = spawn(&mut m, &format!("e{t}"), parent);
            m.set_local_transform(
                e,
                Transform::from_translation([next() as f32 * 1e-3, 1.0, 0.5]),
            )
            .unwrap();
            m.think_after(e, (next() % 30) as f32 / 60.0, next() % 5)
                .unwrap();
            live.push(e);
        }
        if !live.is_empty() && next() % 2 == 0 {
            let victim = live[(next() as usize) % live.len()];
            let _ = m.destroy(victim);
        }
        m.tick(&ctx(t));
        live.retain(|&e| m.is_alive(e));
    }
    let state = m
        .entities()
        .into_iter()
        .map(|e| {
            let w = m.world_transform(e).unwrap().translation;
            (
                e,
                m.world().children_of(e).unwrap().len() as u32,
                w.map(f32::to_bits),
            )
        })
        .collect();
    (rig.take(), state)
}

#[test]
fn the_same_calls_give_the_same_run() {
    let (log1, state1) = scenario();
    let (log2, state2) = scenario();
    assert!(
        log1.len() > 1000,
        "the scenario does something: {}",
        log1.len()
    );
    assert!(log1.iter().any(|e| e.starts_with("destroy")));
    assert!(log1.iter().any(|e| e.starts_with("think")));
    assert!(!state1.is_empty());
    assert_eq!(log1, log2);
    assert_eq!(state1, state2);
}

#[test]
fn spawning_from_records() {
    let rig = Rig::default();
    let mut m = model(&rig);
    let place = Transform::from_translation([10.0, 0.0, 0.0]);
    let records = vec![
        Record {
            placement: Some(place),
            ..Record::new(100, "Thing")
                .member("CEntityProperties", "4", RecordValue::Text("first".into()))
                .member("SThingProperties", "ep_fHealth", RecordValue::Float(25.0))
                .member(
                    "SThingProperties",
                    "ep_penTarget",
                    RecordValue::Ref(Some(300)),
                )
        },
        Record {
            parent: Some(100),
            placement: Some(Transform::from_translation([12.0, 0.0, 0.0])),
            ..Record::new(200, "Boss")
                .member("CEntityProperties", "4", RecordValue::Text("boss".into()))
                .member(
                    "SBossProperties",
                    "21",
                    RecordValue::List(vec![RecordValue::Float(1.0); 3]),
                )
                .member("SBossProperties", "21", RecordValue::Float(900.0))
                .member(
                    "SThingProperties",
                    "ep_penTarget",
                    RecordValue::Ref(Some(999)),
                )
        },
        Record::new(300, "CNotRegisteredEntity"),
        Record {
            parent: Some(555),
            ..Record::new(400, "CNotRegisteredEntity")
        },
        Record::new(500, "Thing").member(
            "SThingProperties",
            "ep_fHealth",
            RecordValue::Text("lots".into()),
        ),
        Record::new(600, "Inert").member("CEntityProperties", "4", RecordValue::Text("x".into())),
    ];
    let report = m.spawn_records(&records);
    assert_eq!(report.entities.len(), 6);
    assert_eq!(report.refused, 0);
    assert_eq!(report.per_class.values().sum::<usize>(), 6);
    assert_eq!(
        report.unknown,
        BTreeMap::from([("CNotRegisteredEntity".to_string(), 2)])
    );
    assert_eq!((report.parents_linked, report.parents_missing), (1, 1));
    assert_eq!(report.refs_unresolved, 1);
    assert_eq!(report.members_unfit, 1, "text for a float");
    // Thing 100: 3 set. Boss 200: label, health (2nd 21 by position), glow, target (null) = 4.
    // Thing 500: label and target missing. Inert: no bindings.
    assert_eq!(report.members_set, 7);
    assert_eq!(report.members_missing, 2);

    let id = |r: u32| {
        report
            .entities
            .iter()
            .find(|(i, _)| *i == r)
            .unwrap()
            .1
            .unwrap()
    };
    let (first, boss, unknown) = (id(100), id(200), id(300));
    assert_eq!(m.get(first, "health").unwrap(), PropertyValue::F32(25.0));
    assert_eq!(
        m.get(first, "label").unwrap(),
        PropertyValue::Text("first".into())
    );
    assert_eq!(
        m.get(first, "target").unwrap(),
        PropertyValue::Entity(unknown)
    );
    assert_eq!(m.get(boss, "health").unwrap(), PropertyValue::F32(900.0));
    assert_eq!(m.get(boss, "glow").unwrap(), PropertyValue::Vec3([1.0; 3]));
    assert_eq!(
        m.get(boss, "target").unwrap(),
        PropertyValue::Entity(EntityId::NULL)
    );
    assert_eq!(m.get(id(500), "health").unwrap(), PropertyValue::F32(100.0));
    // The placeholder keeps what the record asked for.
    assert_eq!(
        m.get(unknown, "source_class").unwrap(),
        PropertyValue::Text("CNotRegisteredEntity".into())
    );
    assert_eq!(m.get(unknown, "record").unwrap(), PropertyValue::U32(300));
    // A record's placement is relative to its parent record.
    assert_eq!(m.parent_of(boss).unwrap(), Some(first));
    assert!(close(
        m.local_transform(boss).unwrap().translation,
        [12.0, 0.0, 0.0]
    ));
    assert!(close(
        m.world_transform(boss).unwrap().translation,
        [22.0, 0.0, 0.0]
    ));
    // Behaviour: Thing and Boss (inherited) run; placeholders and Inert are inert.
    m.tick(&ctx(0));
    let log = rig.take();
    assert_eq!(
        log,
        [
            "init:first",
            "init:boss",
            "init:",
            "step:first",
            "step:boss",
            "step:"
        ]
    );
}

#[test]
fn a_binding_to_a_missing_property_is_refused_and_leaves_nothing() {
    let mut classes: Classes = Classes::new();
    let before = classes.registry().len();
    let err = classes
        .register(
            ClassSpec::new(
                ClassDesc::new("Bad").property(PropertyDesc::new("a", PropertyType::I32)),
            )
            .bind("b", MemberKey::any("1")),
        )
        .err();
    assert_eq!(
        err,
        Some(ClassError::UnknownProperty {
            class: "Bad".into(),
            property: "b".into()
        })
    );
    assert_eq!(classes.registry().len(), before);
    assert!(matches!(
        classes.register(ClassSpec::new(ClassDesc::new(crate::PLACEHOLDER_CLASS))),
        Err(ClassError::Registry(_))
    ));
}
