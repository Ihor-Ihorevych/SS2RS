//! Breakable static models (T09-020b).

use ss2_core::math::Vec3;
use ss2_sim::{Record, RecordValue, Transform};

use super::*;
use crate::macros::ActionOutcome;

fn model(serial: u32) -> Record {
    Record {
        placement: Some(Transform::from_translation([0.0; 3])),
        ..Record::new(serial, "CStaticModelEntity")
    }
    .member("CEntity", "1", RecordValue::Int(serial.into()))
}

fn world() -> (GameplayWorld, EntityId) {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[model(1)]);
    (world, report.entities[0].1.unwrap())
}

fn shoot(world: &mut GameplayWorld, amount: f32, damage_type: DamageType) {
    for target in world.damage_targets_mut() {
        target.receive_damage(DamageHit {
            amount,
            damage_type,
            dealer: PLAYER_TARGET,
            direction: Vec3::X,
            point: Vec3::ZERO,
        });
    }
    world.sync_deaths();
}

fn call(world: &GameplayWorld, id: EntityId, name: &str) -> MacroValue {
    world.static_call(id, name).expect("a static model")
}

#[test]
fn a_model_with_health_breaks_when_the_damage_adds_up() {
    let (mut world, id) = world();
    world.set_static_break_vanishes(1);
    let custom = Custom {
        health: 100,
        body_type: 0,
    };
    world.set_static_phase(1, 0, Some(custom), None);
    shoot(&mut world, 60.0, DamageType::Bullet);
    assert!(!world.is_hidden(id));
    assert_eq!(call(&world, id, "IsDestroyed"), MacroValue::Bool(false));
    assert_eq!(call(&world, id, "GetLastDamage"), MacroValue::Int(60));
    assert_eq!(
        call(&world, id, "GetLastDamager"),
        MacroValue::Entity(player_entity_id(0))
    );
    shoot(&mut world, 60.0, DamageType::Bullet);
    assert!(world.is_hidden(id));
    assert_eq!(call(&world, id, "IsDestroyed"), MacroValue::Bool(true));
}

/// A model whose break is a script's business only reports its hits, and kicks it was told to
/// ignore do not even count.
#[test]
fn a_hit_is_reported_once_and_ignored_kicks_are_not_hits() {
    let (mut world, id) = world();
    world.set_static_break_vanishes(1);
    assert!(matches!(
        world.action_for_test(MacroValue::Entity(id), "macDisableKickingDamage", &[]),
        ActionOutcome::Done
    ));
    assert!(world.arm_static_report(id));
    shoot(&mut world, 30.0, DamageType::Kicking);
    assert!(world.take_static_damaged().is_empty());
    shoot(&mut world, 12.0, DamageType::Bullet);
    assert_eq!(world.take_static_damaged(), [id]);
    shoot(&mut world, 12.0, DamageType::Bullet);
    assert!(world.take_static_damaged().is_empty(), "armed once");
    assert!(!world.is_hidden(id), "no health of its own");
}
