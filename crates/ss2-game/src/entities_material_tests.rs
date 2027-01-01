use ss2_core::math::Vec3;
use ss2_physics::query::PhysMaterialId;
use ss2_sim::{Record, RecordValue, Transform};

use super::*;
use crate::free_body::{MaterialSpeed, Surface, SurfaceTable};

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

/// Material 1 is plain, 2 burns 50 a second, 3 deals 5 every half second to players only.
fn world_with_materials(at: [f32; 3]) -> GameplayWorld {
    let mut world = GameplayWorld::new();
    world.spawn_records(&[puppet(1, at, 1000)]);
    let burn = |amount, period, players_only| {
        Some(MaterialDamage {
            amount,
            period,
            players_only,
        })
    };
    world.surfaces = SurfaceTable::new(vec![Surface::DEFAULT; 3]).with_damages(vec![
        None,
        burn(50.0, 1.0, false),
        burn(5.0, 0.5, true),
    ]);
    world
}

fn on(material: u16) -> impl Fn(Vec3) -> Option<PhysMaterialId> {
    move |_| Some(PhysMaterialId(material))
}

#[test]
fn a_player_on_lava_takes_its_amount_at_once_and_then_once_a_period() {
    let mut world = world_with_materials([500.0, 0.0, 0.0]);
    let ground = on(2);
    let feet = [(0, Vec3::ZERO)];
    let mut taken = Vec::new();
    for _ in 0..250 {
        taken.extend(world.step_material_damage(&feet, 0.01, &ground).0);
    }
    // 2.5 s: at the first step, and 1 s and 2 s later.
    assert_eq!(taken, vec![(0, 50.0, DamageType::Unset); 3]);
}

#[test]
fn plain_ground_and_no_ground_cost_nothing() {
    let mut world = world_with_materials([500.0, 0.0, 0.0]);
    let feet = [(0, Vec3::ZERO)];
    assert!(world.step_material_damage(&feet, 1.0, &on(1)).0.is_empty());
    assert!(
        world
            .step_material_damage(&feet, 1.0, &|_| None)
            .0
            .is_empty()
    );
    // Material 0 (or past the table) is the default surface: no damage.
    assert!(world.step_material_damage(&feet, 1.0, &on(0)).0.is_empty());
    assert!(world.step_material_damage(&feet, 1.0, &on(9)).0.is_empty());
}

#[test]
fn a_puppet_on_lava_is_hurt_and_one_on_a_players_only_material_is_not() {
    let mut world = world_with_materials([500.0, 0.0, 0.0]);
    let id = world.puppets.keys().next().copied().unwrap();
    let health = |w: &GameplayWorld| w.puppet(id).unwrap().health;
    let before = health(&world);
    world.step_material_damage(&[], 0.1, &on(3));
    assert_eq!(
        health(&world),
        before,
        "players-only damage spares a puppet"
    );
    world.step_material_damage(&[], 0.1, &on(2));
    // T09-946: nobody's damage, not an enemy's, which would count six times.
    assert_eq!(health(&world), before - 50.0, "lava hurts it");
}

#[test]
fn a_puppet_lava_kills_is_counted() {
    let mut world = world_with_materials([500.0, 0.0, 0.0]);
    for puppet in world.puppets.values_mut() {
        puppet.health = 10.0;
    }
    let (_, killed) = world.step_material_damage(&[], 0.1, &on(2));
    assert_eq!(killed, 1);
}

#[test]
fn stepping_off_the_material_does_not_restart_its_clock() {
    let mut world = world_with_materials([500.0, 0.0, 0.0]);
    let feet = [(0, Vec3::ZERO)];
    assert_eq!(world.step_material_damage(&feet, 0.1, &on(2)).0.len(), 1);
    assert!(world.step_material_damage(&feet, 0.1, &on(2)).0.is_empty());
    world.step_material_damage(&feet, 0.1, &on(1));
    assert!(world.step_material_damage(&feet, 0.1, &on(2)).0.is_empty());
    // A period after the last blow it burns again, at once.
    world.step_material_damage(&feet, 1.0, &on(1));
    assert_eq!(world.step_material_damage(&feet, 0.1, &on(2)).0.len(), 1);
}

#[test]
fn a_swamp_ticks_every_half_second_for_two_seats_independently() {
    let mut world = world_with_materials([500.0, 0.0, 0.0]);
    let feet = [(0, Vec3::ZERO), (1, Vec3::X)];
    let ground = on(3);
    let mut taken = Vec::new();
    for _ in 0..110 {
        taken.extend(world.step_material_damage(&feet, 0.01, &ground).0);
    }
    // 1.1 s: at 0, 0.5 and 1.0 s for each of the two seats.
    assert_eq!(taken.len(), 6);
    assert!(taken.iter().all(|&(_, a, _)| a == 5.0));
}

#[test]
fn a_floor_slows_who_stands_on_it_and_some_floors_players_only() {
    let mut world = world_with_materials([500.0, 0.0, 0.0]);
    let slow = |multiplier, players_only| MaterialSpeed {
        multiplier,
        players_only,
    };
    // Plain ground, a swamp that slows everyone and lava that slows the players.
    world.surfaces = SurfaceTable::new(vec![Surface::DEFAULT; 3]).with_speeds(vec![
        MaterialSpeed::NONE,
        slow(0.7, false),
        slow(0.75, true),
    ]);
    let material = |m| Some(PhysMaterialId(m));
    assert_eq!(world.player_floor_speed(None), 1.0);
    assert_eq!(world.player_floor_speed(material(1)), 1.0);
    assert_eq!(world.player_floor_speed(material(2)), 0.7);
    assert_eq!(world.player_floor_speed(material(3)), 0.75);
    let id = world.puppets.values().next().unwrap().entity;
    for (ground, factor) in [(2, Some(0.7)), (3, None), (1, None)] {
        world.step_material_damage(&[], 0.01, &on(ground));
        assert_eq!(world.material_slow.get(&id).copied(), factor, "{ground}");
    }
}

/// T03-100: a level whose floors do nothing to a character does not have the floor under each of them looked at (a
/// ray each, every frame); one that does is looked at, once for each.
#[test]
fn the_floor_under_a_character_is_looked_at_only_when_a_floor_can_matter() {
    use std::cell::Cell;
    let looked = Cell::new(0);
    let ground = |_: Vec3| {
        looked.set(looked.get() + 1);
        Some(PhysMaterialId(2))
    };
    let mut world = world_with_materials([500.0, 0.0, 0.0]);
    let plain = SurfaceTable::new(vec![Surface::DEFAULT; 3]);
    let slow = |multiplier, players_only| MaterialSpeed {
        multiplier,
        players_only,
    };
    let burn = |amount, players_only| {
        Some(MaterialDamage {
            amount,
            period: 1.0,
            players_only,
        })
    };
    // Nothing: no rule, rules that change nothing, and rules for players alone.
    for table in [
        plain.clone(),
        plain.clone().with_speeds(vec![MaterialSpeed::NONE; 3]),
        plain
            .clone()
            .with_speeds(vec![MaterialSpeed::NONE, slow(0.5, true), slow(0.5, true)])
            .with_damages(vec![None, burn(5.0, true), burn(0.0, false)]),
    ] {
        world.surfaces = table;
        assert!(!world.surfaces.acts_on_puppets());
        world.step_material_damage(&[], 0.01, &ground);
        assert_eq!(looked.get(), 0);
        assert!(world.material_slow.is_empty());
    }
    // A floor that slows or hurts a character.
    for table in [
        plain.clone().with_speeds(vec![
            MaterialSpeed::NONE,
            slow(0.7, false),
            MaterialSpeed::NONE,
        ]),
        plain
            .clone()
            .with_damages(vec![None, burn(5.0, false), None]),
    ] {
        world.surfaces = table;
        assert!(world.surfaces.acts_on_puppets());
        let before = looked.get();
        world.step_material_damage(&[], 0.01, &ground);
        assert_eq!(looked.get(), before + 1);
    }
}
