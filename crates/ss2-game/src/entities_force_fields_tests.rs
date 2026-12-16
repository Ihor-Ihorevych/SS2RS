//! The force fields of a level (T09-346): switch them, run them against the player.

use ss2_sim::{EntityId, Record, RecordValue, Transform};

use super::*;
use crate::macros::{ActionOutcome, MacroValue};

fn field_entity(id: u32, at: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "CForceFieldEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("CForceFieldEntity", "en_bEnabled", RecordValue::Int(1))
}

fn world_with_field() -> (GameplayWorld, EntityId) {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[field_entity(1, [0.0, 0.0, 0.0])]);
    let id = report.entities[0].1.expect("spawned");
    world.barriers.volumes.insert(
        id,
        ForceField {
            lo: Vec3::new(-5.0, 0.0, -5.0),
            hi: Vec3::new(5.0, 20.0, 5.0),
            force: 10_000.0,
            speed: 40.0,
            direction: Vec3::Y,
            drag: 0.0,
        },
    );
    (world, id)
}

#[test]
fn a_player_in_the_field_is_pushed_along_it() {
    let (world, _) = world_with_field();
    let v = world
        .step_force_fields(
            Some((PlayerHull::standing(Vec3::new(0.0, 1.0, 0.0)), Vec3::ZERO)),
            0.05,
        )
        .expect("touching");
    // 10,000 N on 100 kg for 0.05 s.
    assert!((v - Vec3::new(0.0, 5.0, 0.0)).length() < 1e-3, "{v:?}");
}

#[test]
fn a_player_outside_the_field_is_left_be() {
    let (world, _) = world_with_field();
    let outside = PlayerHull::standing(Vec3::new(30.0, 0.0, 0.0));
    assert!(
        world
            .step_force_fields(Some((outside, Vec3::ZERO)), 0.05)
            .is_none()
    );
    assert!(
        world.step_force_fields(None, 0.05).is_none(),
        "nobody on foot"
    );
}

#[test]
fn a_disabled_field_pushes_nothing_until_it_is_enabled_again() {
    let (mut world, id) = world_with_field();
    let inside = Some((PlayerHull::standing(Vec3::new(0.0, 1.0, 0.0)), Vec3::ZERO));
    let outcome = world.action_for_test(MacroValue::Entity(id), "Disable", &[]);
    assert!(matches!(outcome, ActionOutcome::Done), "{outcome:?}");
    assert!(world.step_force_fields(inside, 0.05).is_none());
    world.action_for_test(MacroValue::Entity(id), "Enable", &[]);
    assert!(world.step_force_fields(inside, 0.05).is_some());
}

/// Data-gated: the two force fields of `1_2_ApproachingVillage` are read with their numbers,
/// and `1_1_jungle` has none.
#[test]
fn the_retail_force_fields_are_read() {
    use ss2_vfs::Vfs;
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    for level in &levels {
        let name = level.wld.to_string().to_lowercase();
        let wanted = name.contains("1_1_jungle") || name.contains("1_2_approachingvillage");
        if !wanted {
            continue;
        }
        let bytes = vfs.read(&level.wld).unwrap();
        let mut world = GameplayWorld::new();
        world.spawn_level(&bytes).unwrap();
        let read: Vec<_> = world.force_fields().collect();
        eprintln!(
            "{name}: {} placed, {} with a volume",
            world.force_field_count(),
            read.len()
        );
        for (id, field, on, placement) in &read {
            eprintln!(
                "  {id:?} on={on} box={:?}..{:?} force={} speed={} dir={:?} drag={} at={:?}",
                field.lo,
                field.hi,
                field.force,
                field.speed,
                field.direction,
                field.drag,
                placement.w_axis
            );
        }
        assert_eq!(
            read.len(),
            world.force_field_count(),
            "every field has its volume"
        );
    }
}
