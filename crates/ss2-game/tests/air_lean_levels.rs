//! Data-gated (skips without `SS2_DATA_DIR`): an enemy aircraft of the retail files leans as it
//! flies at the player (roadmap T09-513). One short run of the AI over a flat floor, a few seconds.

use ss2_core::math::{Quat, Vec3};
use ss2_game::ai::AiProfile;
use ss2_game::entities::{Alignment, GameplayWorld};
use ss2_physics::query::{PhysMaterialId, QueryWorld};
use ss2_physics::spatial::TriMesh;
use ss2_sim::{Record, RecordValue, Transform};

const DB: &str = "Content/SeriousSam2/Databases";

fn floor() -> QueryWorld {
    let v = [
        Vec3::new(-400.0, 0.0, -400.0),
        Vec3::new(400.0, 0.0, -400.0),
        Vec3::new(400.0, 0.0, 400.0),
        Vec3::new(-400.0, 0.0, 400.0),
    ];
    let mut world = QueryWorld::new();
    world
        .set_static(
            TriMesh::new(&v, &[0, 2, 1, 0, 3, 2]).unwrap(),
            vec![PhysMaterialId(0); 2],
        )
        .unwrap();
    world
}

/// The nose's pitch of a puppet: the way its model's front points, radians above the level.
fn pitch_of(rotation: Quat) -> f32 {
    (rotation * Vec3::NEG_Z).y.asin()
}

#[test]
fn a_helicopter_flying_at_the_player_pitches_its_nose_down() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let physics = floor();
    let profile = AiProfile::default();
    let record = Record {
        // Turned round (facing +Z, the player), 9 m out and 12 m up.
        placement: Some(Transform::new([0.0, 1.0, 0.0, 0.0], [0.0, 12.0, -9.0])),
        ..Record::new(1, "SAircraftCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(1))
    .member(
        "SPuppetEntity",
        "en_pppPuppetParams",
        RecordValue::File(format!("{DB}/Puppets/Vehicles/Helicopter.ep")),
    )
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(380))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(380))
    .member(
        "SPuppetEntity",
        "en_pcbCharacterBehavior",
        RecordValue::File(format!("{DB}/Behaviors/Vehicles/Helicopter.cb")),
    );
    let mut world = GameplayWorld::new();
    let id = world.spawn_records(&[record]).entities[0].1.unwrap();
    world.resolve_enemy_attacks(&vfs, &profile);
    world.puppet_mut(id).unwrap().alignment = Alignment::Evil;
    let eye = Vec3::new(0.0, 1.95, 0.0);
    world.sync_player(0, Vec3::ZERO, true, 100.0);
    let (mut lowest, mut start) = (0.0_f32, None);
    for _ in 0..360 {
        world.think_ai(&physics, &[eye], &profile, 1.0 / 60.0);
        let puppet = world.puppet(id).unwrap();
        let (_, rotation, _) = puppet.model_transform.to_scale_rotation_translation();
        start.get_or_insert(puppet.position);
        lowest = lowest.min(pitch_of(rotation));
    }
    let moved = world.puppet(id).unwrap().position.distance(start.unwrap());
    println!(
        "moved {moved:.1} m, nose down by up to {:.1} degrees",
        -lowest.to_degrees()
    );
    assert!(moved > 20.0, "it flew at the player ({moved} m)");
    assert!(
        lowest < -5.0_f32.to_radians(),
        "the nose went down by {:.1} degrees",
        -lowest.to_degrees()
    );
    assert!(
        lowest > -46.0_f32.to_radians(),
        "no more than the helicopter's 45 degrees"
    );
}
