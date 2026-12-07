//! Healing and flight (T09-020b).

use ss2_core::math::Vec3;
use ss2_sim::{Record, RecordValue, Transform};

use super::*;
use crate::macros::MacroValue;
use crate::puppet_body::{Healing, PuppetBody};

#[test]
fn a_flight_to_a_marker_arrives_and_a_pass_goes_on() {
    let mut vigour = Vigour::default();
    let goal = Vec3::new(0.0, 10.0, 10.0);
    let mut at = Vec3::ZERO;
    for _ in 0..100 {
        at = fly(&mut vigour, at, goal, false, 5.0, 1.0, 0.1);
    }
    assert_eq!(at, goal);
    // A pass from above never goes under the foe, and does not stop at it.
    let foe = Vec3::ZERO;
    let mut at = Vec3::new(0.0, 20.0, 20.0);
    for _ in 0..80 {
        at = fly(&mut vigour, at, foe, true, 10.0, 0.5, 0.1);
        assert!(at.y >= 0.0);
    }
    assert!(at.distance(foe) > 5.0, "it went past: {at}");
}

/// Under its start health a puppet heals to the end health, unless a script forbids it.
#[test]
fn a_puppet_heals_to_its_end_health_while_allowed() {
    let mut world = GameplayWorld::new();
    let record = Record {
        placement: Some(Transform::from_translation([0.0; 3])),
        ..Record::new(1, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(1))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100));
    let id = world.spawn_records(&[record]).entities[0].1.unwrap();
    let puppet = world.puppets.get_mut(&id).unwrap();
    puppet.body = Some(PuppetBody {
        stretch: 1.0,
        view_origin: Vec3::ZERO,
        shoot_target: Vec3::ZERO,
        max_health: None,
        healing: Some(Healing {
            start: 60.0,
            end: 80.0,
            per_second: 10.0,
        }),
        kick: None,
    });
    puppet.health = 40.0;
    let allow = |world: &mut GameplayWorld, on: bool| {
        world.action_for_test(
            MacroValue::Entity(id),
            "macAllowRecharging",
            &[MacroValue::Bool(on)],
        );
    };
    let run = |world: &mut GameplayWorld, ticks: u32| {
        for _ in 0..ticks {
            world.step_vigour(0.25);
        }
        world.puppet(id).unwrap().health
    };
    allow(&mut world, false);
    assert_eq!(run(&mut world, 8), 40.0);
    allow(&mut world, true);
    let some = run(&mut world, 9);
    assert!((some - 60.0).abs() <= 2.0, "10 a second for 2 s: {some}");
    let full = run(&mut world, 40);
    assert!((80.0..=81.0).contains(&full), "stops at the end: {full}");
    assert!(!world.puppet(id).unwrap().vigour.healing());
}
