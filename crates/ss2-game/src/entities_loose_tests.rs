//! T08-146: the list of loose colliders is made with one list of volumes for all the puppets, and an enemy's shot asks only
//! for the characters; both give what the code before gave, in the same order.

use ss2_core::math::Vec3;
use ss2_sim::{Record, RecordValue, Transform};

use super::*;

fn puppet(id: u32, at: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
}

fn world() -> GameplayWorld {
    let mut world = GameplayWorld::new();
    let records: Vec<Record> = (1..=14)
        .map(|i| puppet(i, [i as f32 * 3.0, (i % 3) as f32, 20.0 - i as f32]))
        .collect();
    let report = world.spawn_records(&records);
    // One is hidden by a script and one is dead: neither is a collider.
    let ids: Vec<_> = report.entities.iter().filter_map(|(_, id)| *id).collect();
    world.puppet_mut(ids[2]).unwrap().hidden = true;
    world.puppet_mut(ids[5]).unwrap().alive = false;
    world
}

/// The list as it was made before T08-146: a list of volumes of its own for each puppet.
fn loose_as_before(world: &GameplayWorld) -> Vec<DynamicCollider> {
    let ridden = world.player_ridden();
    let mut all = Vec::new();
    for p in world.puppets.values() {
        if !p.present() || ridden.contains(&p.entity) {
            continue;
        }
        all.extend(
            p.hit_volumes()
                .into_iter()
                .map(|(position, shape)| DynamicCollider {
                    id: p.collider_id,
                    layers: crate::hull::PUPPET_LAYER,
                    shape,
                    position,
                    material: PhysMaterialId::default(),
                }),
        );
    }
    all.extend(world.corpse_colliders());
    all.extend(world.prop_colliders());
    all.extend(world.door_colliders());
    world.push_posed_part_colliders(&mut all);
    all.extend(world.diamond_colliders());
    all
}

#[test]
fn the_loose_colliders_are_those_of_the_per_puppet_lists_in_the_same_order() {
    let world = world();
    let now = world.loose_colliders();
    assert!(now.len() >= 12, "{} colliders", now.len());
    assert_eq!(now, loose_as_before(&world));
}

#[test]
fn the_characters_are_the_loose_colliders_on_the_puppet_layer() {
    let world = world();
    let expected: Vec<DynamicCollider> = loose_as_before(&world)
        .into_iter()
        .filter(|c| c.layers == crate::hull::PUPPET_LAYER)
        .collect();
    assert!(!expected.is_empty());
    assert_eq!(world.character_colliders(), expected);
}

#[test]
fn a_puppets_volumes_into_a_used_list_are_its_own() {
    let world = world();
    let mut out = vec![(Vec3::ONE, ss2_physics::query::Shape::Sphere { radius: 9.0 })];
    for p in world.alive_puppets() {
        p.hit_volumes_into(&mut out);
        assert_eq!(out, p.hit_volumes());
    }
}
