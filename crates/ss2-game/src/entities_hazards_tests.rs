use ss2_core::math::{Mat4, Vec3};
use ss2_sim::{Record, RecordValue, Transform};

use super::*;

fn puppet(id: u32, at: [f32; 3], health: i64) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Grunt".into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(health))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(health))
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
    .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
}

/// A record that places an entity at `at`, to carry a killer.
fn carrier(id: u32, at: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "SKillerEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Killer".into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
}

/// A ball of 2 m radius.
fn ball() -> Killer {
    Killer::new(0, [4.0, 0.0, 0.0], Mat4::IDENTITY)
}

#[test]
fn a_killer_kills_the_puppet_whose_hull_reaches_it_and_hurts_the_player() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[
        carrier(1, [0.0, 4.0, 0.0]),
        puppet(2, [0.0, 0.0, 0.0], 100_000),
        puppet(3, [50.0, 0.0, 0.0], 100),
    ]);
    let id = |i: usize| report.entities[i].1.expect("spawned");
    world.insert_killer(id(0), ball());
    // The ball reaches down to 2 m: the first puppet's feet are outside it, its hull is not.
    world.puppet_mut(id(1)).unwrap().hull = crate::hull::Hull {
        radius: 0.5,
        bottom: 0.0,
        top: 2.5,
        reach: 0.5,
    };
    let player = PlayerHull::standing(Vec3::new(1.0, 2.0, 0.0));
    let hits = world.step_killers(Some(player), 0.02);
    assert_eq!(hits.puppets_killed, 1);
    assert_eq!(hits.player, vec![(KILL_SENTINEL, DamageType::Killer)]);
    assert_eq!(world.sync_deaths(), 1);
    assert!(world.puppet(id(2)).is_some(), "the far one lives");
}

#[test]
fn a_puppet_that_fell_out_of_the_level_dies_of_the_abyss() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[
        puppet(1, [0.0, -500.0, 0.0], 100_000),
        puppet(2, [0.0, 0.0, 0.0], 100),
    ]);
    let id = |i: usize| report.entities[i].1.expect("spawned");
    assert_eq!(world.kill_fallen_puppets(-100.0), 1);
    assert_eq!(world.sync_deaths(), 1);
    assert_eq!(world.kill_fallen_puppets(-100.0), 0);
    assert!(world.puppet(id(1)).is_some(), "the one on the floor lives");
}

#[test]
fn a_periodic_killer_takes_its_amount_once_a_period() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[carrier(1, [0.0, 0.0, 0.0])]);
    let mut killer = ball();
    killer.instant = false;
    killer.period = 0.5;
    killer.amount = 5.0;
    world.insert_killer(report.entities[0].1.unwrap(), killer);
    let player = PlayerHull::standing(Vec3::ZERO);
    let mut hits = Vec::new();
    for _ in 0..80 {
        hits.extend(world.step_killers(Some(player), 0.02).player);
    }
    assert_eq!(hits, vec![(5.0, DamageType::Killer); 3]);
}

#[test]
fn a_periodic_killer_keeps_its_victims_across_a_save() {
    // T09-316: the list of last-damaged entities is part of the saved killer (and of the chapter
    // save a respawn goes back to), so a load does not give everyone a fresh period.
    let mut killer = ball();
    killer.instant = false;
    killer.period = 1.0;
    killer.amount = 5.0;
    let victim = player_entity_id(0);
    assert_eq!(killer.periodic_damage(victim, 10.0), None);
    let bytes = rmp_serde::to_vec_named(&killer).unwrap();
    let mut loaded: Killer = rmp_serde::from_slice(&bytes).unwrap();
    assert_eq!(loaded, killer);
    assert_eq!(loaded.periodic_damage(victim, 10.5), None, "same period");
    assert_eq!(loaded.periodic_damage(victim, 11.0), Some(5.0));
}
