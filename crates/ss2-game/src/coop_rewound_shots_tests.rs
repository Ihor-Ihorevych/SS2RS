//! Everything a remote player's shot asks of the world is answered as he saw it (T08-010b), without game data:
//! the exact line of a pellet, the saw and the beam go through [`PlaySession::physics`], the auto-aim through the
//! puppets themselves.

use std::sync::Arc;

use ss2_physics::ballistics::{ignore_collider, ray_hit};
use ss2_sim::{Record, RecordValue, Transform};
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use super::*;
use crate::entities::Alignment;
use crate::play::PlayInput;
use crate::projectile::DamageTarget as _;

const DT: f32 = 1.0 / 60.0;
/// How far the enemy runs to the side in a tick, metres (15 m/s).
const STEP: f32 = 0.25;

/// A game of two with an enemy 10 m ahead that has run to the side for 12 ticks; the enemy and where it was at
/// each tick.
fn a_running_enemy() -> (PlaySession, EntityId, Vec<(u32, Vec3)>) {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut s = PlaySession::new(room, physics);
    for _ in 0..30 {
        s.update(&PlayInput::default(), DT);
    }
    assert!(s.seat_player(PlayerSlot(1), "Two"));
    let camera = s.aim_camera();
    let start = camera.position + camera.forward() * 10.0 - Vec3::Y * 0.5;
    let record = Record {
        placement: Some(Transform::from_translation(start.to_array())),
        ..Record::new(1, "SLeggedCharacterEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Foe".into()))
    .member("CEntity", "1", RecordValue::Int(1))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(1000))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(1000));
    let id = s.gameplay.spawn_records(&[record]).entities[0].1.unwrap();
    s.gameplay.puppet_mut(id).unwrap().alignment = Alignment::Evil;
    let side = camera.rotation * Vec3::X;
    let mut seen = Vec::new();
    for i in 0..12 {
        let at = start + side * STEP * i as f32;
        s.gameplay.puppet_mut(id).unwrap().position = at;
        s.physics.set_dynamic(s.gameplay.colliders());
        s.record_lag_tick();
        seen.push((s.net_tick(), at));
    }
    (s, id, seen)
}

/// Whether the exact line from the eye to `at` (the enemy's own place) meets its body.
fn line_meets(s: &PlaySession, id: EntityId, at: Vec3) -> bool {
    let body = s.gameplay.puppet(id).unwrap();
    let eye = s.camera().position;
    let way = at + (body.shoot_target() - body.position) - eye;
    ray_hit(
        &s.physics,
        eye,
        way,
        way.length() + 1.0,
        &ignore_collider(None),
    )
    .is_some_and(|h| h.collider == Some(body.collider_id()))
}

#[test]
fn the_exact_line_of_a_shot_meets_the_enemy_where_its_shooter_saw_it() {
    let (mut s, id, seen) = a_running_enemy();
    let (view_tick, then) = seen[3];
    let now = seen[11].1;
    assert!((now - then).length() > 1.5);
    let (at_then, at_now) = s.with_rewound_world(view_tick, |w| {
        (line_meets(w, id, then), line_meets(w, id, now))
    });
    assert!(at_then, "aimed at what he saw");
    assert!(!at_now, "and it is not in two places at once");
    // Afterwards the world is the live one again.
    assert!(line_meets(&s, id, now) && !line_meets(&s, id, then));
}

#[test]
fn an_auto_aimed_shot_bends_to_where_its_shooter_saw_the_enemy() {
    let (mut s, id, seen) = a_running_enemy();
    s.set_auto_aim_hands(true);
    // Two ticks after the start: still under the crosshair of the shooter, no longer near it now.
    let (view_tick, then) = seen[2];
    let to_shoot_at = {
        let body = s.gameplay.puppet(id).unwrap();
        body.shoot_target() - body.position
    };
    assert_eq!(s.auto_aimed(), None, "2.75 m to the side at 10 m");
    let aimed = s
        .with_rewound_world(view_tick, |w| w.auto_aimed())
        .expect("he had it in his sights");
    assert_eq!(aimed.entity, id);
    assert!(
        (aimed.shoot_point - (then + to_shoot_at)).length() < 1.0e-3,
        "{aimed:?} vs {then:?}"
    );
    assert_eq!(s.auto_aimed(), None);
}

#[test]
fn an_enemy_that_is_gone_does_not_stop_a_shot_at_where_it_was() {
    let (mut s, id, seen) = a_running_enemy();
    let collider = s.gameplay.puppet(id).unwrap().collider_id();
    s.gameplay.puppet_mut(id).unwrap().hidden = true;
    s.physics.set_dynamic(s.gameplay.colliders());
    let there = s.with_rewound_world(seen[3].0, |w| w.physics.dynamic_position(collider));
    assert_eq!(there, None);
}

/// T08-197: a guest shows the lifts where they are when the host plays its input. A shot of any tick meets them where they
/// are now, and the bodies where they were.
#[test]
fn a_shot_meets_a_lift_where_it_is_now() {
    for hit_as_its_entity in [false, true] {
        a_lift_is_where_it_was(hit_as_its_entity);
    }
}

fn a_lift_is_where_it_was(hit_as_its_entity: bool) {
    const LIFT: u32 = super::between_tests::SERIAL;
    let sorted = |colliders: &mut dyn Iterator<Item = DynamicCollider>| {
        let mut all: Vec<_> = colliders.collect();
        all.sort_by_key(|c| c.id);
        all
    };
    let (mut s, mover) = super::between_tests::lift_session();
    s.seat_player(PlayerSlot(1), "Two");
    if hit_as_its_entity {
        s.gameplay
            .register_static_breakables(vec![crate::entities::StaticSetup::vanishing(LIFT)]);
    }
    let rider = s.gameplay.alive_puppets().next().unwrap();
    let (rider, body) = (rider.entity, rider.collider_id());
    let lift = s.gameplay.static_model_by_serial(LIFT).unwrap();
    let mut seen = Vec::new();
    for tick in 0..MAX_REWIND_TICKS + 10 {
        if tick == 30 {
            s.gameplay.mover_play(mover, 4.0);
        }
        s.gameplay.think_mechanisms(DT);
        s.record_lag_tick();
        let all = sorted(&mut s.gameplay.colliders().into_iter());
        seen.push((s.net_tick(), all));
    }
    let seen = &seen[seen.len() - MAX_REWIND_TICKS as usize..seen.len() - 1];
    assert!(seen[0].1 == seen[1].1 && seen[27].1 != seen[28].1);
    let all = &seen[0].1;
    let boxes: Vec<_> = all.iter().filter(|c| c.id != body).collect();
    let in_world = |then: &[DynamicCollider], now: &[DynamicCollider]| {
        let bodies = then.iter().filter(|c| c.id == body).copied();
        let lifts = now.iter().filter(|c| c.id != body).copied();
        sorted(&mut bodies.chain(lifts))
    };
    let as_one = boxes.iter().all(|c| c.id == boxes[0].id);
    assert!(boxes.len() > 1 && as_one == hit_as_its_entity);
    // What a shot may hit: what has an entity.
    let mut targets = BTreeSet::from([body]);
    targets.extend(hit_as_its_entity.then_some(boxes[0].id));
    let steps = [
        (None, all.len()),
        (Some((rider, "Disappear")), boxes.len()),
        (Some((lift, "Disappear")), 0),
        (Some((lift, "Appear")), boxes.len()),
    ];
    for (step, (what, left)) in steps.into_iter().enumerate() {
        if let Some((entity, action)) = what {
            let target = crate::macros::MacroValue::Entity(entity);
            s.gameplay.action_for_test(target, action, &[]);
        }
        let now = sorted(&mut s.gameplay.colliders().into_iter());
        assert_eq!(now.len(), left, "step {step}");
        for (tick, then) in seen {
            let kept = s.rewound_puppet_positions(*tick).unwrap();
            assert!(kept.iter().eq(then.iter().filter(|c| c.id == body)));
            let mut still = in_world(then, &now);
            still.retain(|c| now.iter().any(|n| n.id == c.id));
            let (met, hit) = s.with_rewound_world(*tick, |s| {
                let hit = s.shot_world(&targets, std::iter::empty());
                let sorted = |w: &QueryWorld| sorted(&mut w.moving().iter().copied());
                (sorted(&s.physics), sorted(&hit))
            });
            assert_eq!(met, still, "step {step}, tick {tick}");
            still.retain(|c| targets.contains(&c.id));
            assert_eq!(hit, still, "step {step}, tick {tick}");
            let after = sorted(&mut s.physics.moving().iter().copied());
            assert_eq!(after, now, "step {step}, tick {tick}");
        }
    }
}

#[test]
fn a_client_names_the_tick_nearest_to_what_it_shows() {
    for tick in [1, 59, 60, 61, 100_000] {
        let at = tick_time_us(tick);
        for (off, expected) in [(0, tick), (8_000, tick), (9_000, tick + 1)] {
            assert_eq!(tick_at_us(at + off), expected, "{tick} + {off} us");
        }
    }
    assert_eq!(tick_at_us(u64::MAX), u32::MAX);
}
