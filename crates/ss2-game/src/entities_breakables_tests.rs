//! Tests of the static models that break (hand-built records and setups).

use ss2_sim::Transform;

use super::*;
use crate::projectile::{DamageType, met};
use crate::props::Custom;

fn model(id: u32) -> Record {
    Record {
        placement: Some(Transform::from_translation([0.0; 3])),
        ..Record::new(id, "CStaticModelEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
}

fn phase(name: &str, health: i32) -> PhaseData {
    PhaseData {
        model: name.into(),
        // Body type 0 takes a bullet in full.
        custom: Some(Custom {
            range: None,
            health,
            body_type: 0,
        }),
        breaks: true,
    }
}

/// A palm of two phases at the origin; its triangles are 0..2, then 2..4.
fn palm(serial: u32) -> StaticSetup {
    let around = Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0));
    StaticSetup {
        serial,
        phases: vec![phase("palm.mdl", 80), phase("stump.mdl", 10)],
        bounds: vec![around, around],
        triangles: vec![0..2, 2..4],
        scene_index: Some(0),
        stretch: 1.0,
    }
}

fn world(records: &[Record], setups: Vec<StaticSetup>) -> (GameplayWorld, Vec<EntityId>) {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(records);
    let ids = report.entities.iter().map(|e| e.1.unwrap()).collect();
    world.set_event_log(true);
    world.register_static_breakables(setups);
    (world, ids)
}

fn hit(world: &mut GameplayWorld, amount: f32, damage_type: DamageType) {
    for target in world.damage_targets_mut() {
        target.receive_damage(DamageHit {
            amount,
            damage_type,
            dealer: PLAYER_TARGET,
            direction: Vec3::X,
            point: Vec3::ZERO,
        });
    }
}

fn destroyed(world: &mut GameplayWorld) -> Vec<EntityId> {
    world
        .take_event_log()
        .into_iter()
        .filter(|(name, _)| name == "Destroyed")
        .filter_map(|(_, id)| id)
        .collect()
}

#[test]
fn shots_break_a_model_into_its_next_phase_and_then_away() {
    let (mut world, ids) = world(&[model(1)], vec![palm(1)]);
    // Its own triangle is it, the next phase's is not yet.
    let shot = |triangle| ss2_physics::query::Hit {
        distance: 1.0,
        point: Vec3::ZERO,
        normal: Vec3::Y,
        material: ss2_physics::query::PhysMaterialId::default(),
        collider: None,
        started_overlapping: false,
        triangle: Some(triangle),
    };
    let targets = world.damage_target_refs();
    assert!(met(targets[0], &shot(1)) && !met(targets[0], &shot(2)));
    drop(targets);

    hit(&mut world, 50.0, DamageType::Piercing);
    assert!(world.settle_scenery().is_empty(), "80 health is not spent");
    hit(&mut world, 50.0, DamageType::Piercing);
    assert_eq!(world.settle_scenery(), [(0..2, false), (2..4, true)]);
    assert_eq!(world.broken_scenery().collect::<Vec<_>>(), [(0, 1)]);
    assert_eq!(destroyed(&mut world), [ids[0]]);
    assert!(!world.is_hidden(ids[0]), "a stump is left");

    hit(&mut world, 50.0, DamageType::Piercing);
    assert_eq!(world.settle_scenery(), [(2..4, false)]);
    assert!(world.is_hidden(ids[0]));
    assert!(world.damage_targets_mut().is_empty());
}

#[test]
fn damage_far_apart_does_not_add_up() {
    let (mut world, _) = world(&[model(1)], vec![palm(1)]);
    hit(&mut world, 50.0, DamageType::Piercing);
    world.think_mechanisms(0.2);
    hit(&mut world, 50.0, DamageType::Piercing);
    assert!(world.settle_scenery().is_empty());
}

#[test]
fn a_kick_takes_every_phase_unless_a_script_says_otherwise() {
    let (mut world, ids) = world(&[model(1), model(2)], vec![palm(1), palm(2)]);
    world.action_for_test(
        MacroValue::Entity(ids[1]),
        "macDisableKickedDestructionCascading",
        &[],
    );
    hit(&mut world, 1000.0, DamageType::Kicking);
    world.sync_deaths();
    assert!(world.is_hidden(ids[0]));
    assert_eq!(world.static_breakable(ids[1]).unwrap().phase(), 1);
}

#[test]
fn a_model_with_destruction_disabled_stays_and_still_says_it_was_destroyed() {
    let kept = model(1).member(
        "CStaticModelProperties",
        "ep_bDisableDestruction",
        RecordValue::Int(1),
    );
    let (mut world, ids) = world(&[kept], vec![palm(1)]);
    hit(&mut world, 1000.0, DamageType::Piercing);
    assert!(world.settle_scenery().is_empty());
    assert_eq!(destroyed(&mut world), [ids[0]]);
}

#[test]
fn what_is_parented_to_a_model_breaks_with_it() {
    let child = Record {
        parent: Some(1),
        ..model(2)
    };
    let (mut world, ids) = world(&[model(1), child], vec![palm(1), palm(2)]);
    world.action_for_test(MacroValue::Entity(ids[0]), "macDestroyOnePhase", &[]);
    assert_eq!(world.static_breakable(ids[1]).unwrap().phase(), 1);
    assert_eq!(destroyed(&mut world), ids);
}

#[test]
fn reported_damage_is_said_once() {
    let (mut world, ids) = world(&[model(1)], vec![palm(1)]);
    world.action_for_test(MacroValue::Entity(ids[0]), "ReportDamage", &[]);
    hit(&mut world, 1.0, DamageType::Piercing);
    hit(&mut world, 1.0, DamageType::Piercing);
    for _ in 0..3 {
        world.think_triggers(0.05, Vec3::splat(100.0));
    }
    let log = world.take_event_log();
    let damaged = ("Damaged".to_string(), Some(ids[0]));
    assert_eq!(log.iter().filter(|e| **e == damaged).count(), 1);
}

#[test]
fn a_break_is_told_and_range_damage_leaves_a_blast() {
    let mut setup = palm(1);
    setup.stretch = 2.0;
    if let Some(custom) = &mut setup.phases[0].custom {
        custom.range = Some(crate::props::RangeDamage {
            damage: 40.0,
            hot_spot: 1.0,
            falloff: 5.0,
            impulse: 0.0,
            up_ratio: 0.0,
        });
    }
    let (mut world, ids) = world(&[model(1)], vec![setup]);
    hit(&mut world, 100.0, DamageType::Piercing);
    world.settle_scenery();
    let broke = world.take_model_breaks();
    assert_eq!((broke.len(), broke[0].stretch), (1, 2.0));
    assert_eq!(broke[0].model, "palm.mdl");
    let blasts = world.take_death_explosions();
    assert_eq!((blasts.len(), blasts[0].entity), (1, ids[0]));
    assert_eq!(blasts[0].explosion.damage, 40.0);

    // The stump has none.
    hit(&mut world, 100.0, DamageType::Piercing);
    world.settle_scenery();
    assert_eq!(world.take_model_breaks()[0].model, "stump.mdl");
    assert!(world.take_death_explosions().is_empty());
}
