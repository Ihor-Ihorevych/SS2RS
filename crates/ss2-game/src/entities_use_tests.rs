//! The events the scripts wait for that the player causes (T09-027b): `Used`, `Died` and
//! `Destroyed`.

use ss2_core::math::Vec3;
use ss2_sim::{Record, RecordValue, Transform};

use super::*;
use crate::macros::MacroValue;
use crate::projectile::{DamageHit, DamageType, TargetId};

fn model(id: u32) -> Record {
    Record {
        placement: Some(Transform::from_translation([0.0; 3])),
        ..Record::new(id, "CStaticModelEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
}

fn puppet(id: u32) -> Record {
    Record {
        placement: Some(Transform::from_translation([5.0, 0.0, 0.0])),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
}

fn world(records: &[Record]) -> (GameplayWorld, Vec<EntityId>) {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(records);
    let ids = report.entities.iter().map(|e| e.1.unwrap()).collect();
    world.set_event_log(true);
    (world, ids)
}

#[test]
fn a_usable_model_gets_used_and_only_while_usage_is_on() {
    let (mut world, ids) = world(&[model(1)]);
    let id = ids[0];
    assert!(!world.use_entity(id), "usage is off as placed");
    world.action_for_test(MacroValue::Entity(id), "EnableUsage", &[]);
    assert_eq!(
        world.usage_targets(),
        [UsageTarget {
            entity: id,
            position: Vec3::ZERO
        }]
    );
    assert_eq!(world.static_serial_of(id), Some(1));
    assert!(world.use_entity(id));
    assert_eq!(world.take_event_log(), [("Used".to_string(), Some(id))]);
    world.action_for_test(MacroValue::Entity(id), "DisableUsage", &[]);
    assert!(!world.use_entity(id));
    assert!(world.usage_targets().is_empty());
}

#[test]
fn a_killed_puppet_says_it_died_once() {
    let (mut world, ids) = world(&[puppet(1)]);
    for target in world.damage_targets_mut() {
        target.receive_damage(DamageHit {
            impulse: None,
            amount: 1.0e6,
            damage_type: DamageType::Piercing,
            dealer: TargetId(0),
            direction: Vec3::X,
            point: Vec3::ZERO,
        });
    }
    world.sync_deaths();
    world.sync_deaths();
    let died = |(name, _): &&(String, Option<EntityId>)| name == "Died";
    let log = world.take_event_log();
    assert_eq!(log.iter().filter(died).count(), 1);
    assert!(log.contains(&("Died".to_string(), Some(ids[0]))));
}

#[test]
fn a_model_that_vanishes_when_destroyed_says_so_once() {
    let (mut world, ids) = world(&[model(1)]);
    world.register_static_breakables(vec![crate::entities::StaticSetup::vanishing(1)]);
    for _ in 0..2 {
        world.action_for_test(MacroValue::Entity(ids[0]), "macDestroyOnePhase", &[]);
    }
    assert!(world.is_hidden(ids[0]));
    assert_eq!(
        world.take_event_log(),
        [("Destroyed".to_string(), Some(ids[0]))]
    );
}
