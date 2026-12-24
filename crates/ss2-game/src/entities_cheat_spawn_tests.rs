use ss2_core::math::{Quat, Vec3};
use ss2_sim::RecordValue;

use crate::entities::GameplayWorld;
use crate::entities::tests::puppet_record;

fn level_with_a_kleer() -> GameplayWorld {
    let mut world = GameplayWorld::new();
    let kleer = puppet_record(7, 100, 100, 0, 0).member(
        "SPuppetEntity",
        "en_pppPuppetParams",
        RecordValue::Text("Databases/Puppets/Kleer.ep".into()),
    );
    world.spawn_records(&[kleer]);
    world
}

#[test]
fn a_character_of_the_level_is_made_once_more_by_its_file_or_class() {
    let mut world = level_with_a_kleer();
    assert_eq!(world.cheat_spawn_names(), ["kleer"]);
    let at = Vec3::new(5.0, 0.0, -3.0);
    let id = world.cheat_spawn("Kleer", at, Quat::IDENTITY).unwrap();
    let made = world.puppet(id).unwrap();
    assert_eq!(made.position, at);
    assert_eq!(
        made.params_path.as_deref(),
        Some("Databases/Puppets/Kleer.ep")
    );
    assert!(
        world
            .cheat_spawn("sleggedcharacterentity", at, Quat::IDENTITY)
            .is_some()
    );
    assert_eq!(world.puppet_count(), 3);
    assert!(world.cheat_spawn("beast", at, Quat::IDENTITY).is_none());
    assert_eq!(world.puppet_count(), 3);
}

#[test]
fn a_copy_of_a_puppet_placed_without_a_behaviour_has_none_either() {
    let mut world = GameplayWorld::new();
    let statue = puppet_record(7, 100, 100, 0, 0)
        .member(
            "SPuppetEntity",
            "en_pppPuppetParams",
            RecordValue::Text("Databases/Puppets/Statue.ep".into()),
        )
        .member(
            "SPuppetProperties",
            "ep_pcbCharacterBehavior",
            RecordValue::Ref(None),
        );
    world.spawn_records(&[statue]);
    let id = world
        .cheat_spawn("statue", Vec3::ZERO, Quat::IDENTITY)
        .unwrap();
    assert!(world.puppet(id).unwrap().passive);
}
