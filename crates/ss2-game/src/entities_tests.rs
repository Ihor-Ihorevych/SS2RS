use ss2_core::math::{Mat4, Vec3};
use ss2_sim::{Record, RecordValue, Transform, World};

use crate::difficulty::{Difficulty, DifficultyTable};
use crate::projectile::{DamageTarget, DamageType};

use super::*;

fn chapter_info_record(id: u32, position: [f32; 3], start_health: i64, start_armor: i64) -> Record {
    Record {
        placement: Some(Transform::from_translation(position)),
        ..Record::new(id, "CChapterInfoEntity")
    }
    .member(
        "CEntityProperties",
        "4",
        RecordValue::Text("Chapter001".into()),
    )
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member(
        "CChapterInfoEntity",
        "en_slHealth",
        RecordValue::Int(start_health),
    )
    .member(
        "CChapterInfoEntity",
        "en_slArmor",
        RecordValue::Int(start_armor),
    )
}

fn puppet_record(id: u32, health: i64, health_max: i64, armor: i64, armor_max: i64) -> Record {
    Record {
        placement: Some(Transform::from_translation([1.0, 2.0, 3.0])),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member(
        "CEntityProperties",
        "4",
        RecordValue::Text("Beheader".into()),
    )
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(health))
    .member(
        "SPuppetEntity",
        "en_slHealthMax",
        RecordValue::Int(health_max),
    )
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(armor))
    .member(
        "SPuppetEntity",
        "en_slArmorMax",
        RecordValue::Int(armor_max),
    )
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
}

// ---- the armour-absorption split (`docs/re/puppet-damage.md`) ------------------------------

#[test]
fn the_armour_split_matches_the_specs_own_test_vectors() {
    // "50-dmg bullet, player 100H/50A, Normal -> armour 17, health 83".
    let (mut health, mut armor) = (100.0_f32, 50.0_f32);
    let dead = apply_armor_split(50.0, &mut health, &mut armor);
    assert_eq!((health, armor, dead), (83.0, 17.0, false));

    // Armour-exhausted case: 100H/10A, D=50 -> new armour 0, new health 60 (10+40=50).
    let (mut health, mut armor) = (100.0_f32, 10.0_f32);
    let dead = apply_armor_split(50.0, &mut health, &mut armor);
    assert_eq!((health, armor, dead), (60.0, 0.0, false));

    // Health and armour lost together always equal D exactly.
    for (h0, a0, d) in [(100.0, 50.0, 50.0), (100.0, 10.0, 50.0), (37.0, 5.0, 12.0)] {
        let (mut h, mut a) = (h0, a0);
        let _ = apply_armor_split(d, &mut h, &mut a);
        assert_eq!((h0 - h) + (a0 - a), d, "h0={h0} a0={a0} d={d}");
    }
}

#[test]
fn zero_health_is_death_and_a_non_positive_amount_does_nothing() {
    let (mut health, mut armor) = (10.0_f32, 0.0_f32);
    assert!(apply_armor_split(10.0, &mut health, &mut armor));
    assert_eq!((health, armor), (0.0, 0.0));

    let (mut health, mut armor) = (10.0_f32, 0.0_f32);
    assert!(!apply_armor_split(0.0, &mut health, &mut armor));
    assert_eq!((health, armor), (10.0, 0.0), "zero damage changes nothing");
    assert!(
        !apply_armor_split(-5.0, &mut health, &mut armor),
        "healing is not modelled; negative damage is a no-op"
    );

    let (mut health, mut armor) = (0.0_f32, 5.0_f32);
    assert!(
        apply_armor_split(0.0, &mut health, &mut armor),
        "already at zero health stays dead even with no damage"
    );
}

#[test]
fn the_kill_sentinel_zeroes_both_directly() {
    let (mut health, mut armor) = (200.0_f32, 200.0_f32);
    assert!(apply_armor_split(2_147_483_647.0, &mut health, &mut armor));
    assert_eq!((health, armor), (0.0, 0.0));
}

// ---- the player's own damage, scaled by difficulty (`docs/re/puppet-damage.md`) -------------

#[test]
fn the_player_takes_damage_scaled_by_the_difficulty_multiplier_then_the_same_split() {
    // Tourist's player_damage multiplier is x0.2: a raw hit of 250 scales to 50, which then
    // splits exactly as the spec's own 100H/50A vector above (17 armour, 83 health).
    let tourist = DifficultyTable::PC.get(Difficulty::Tourist);
    let (mut health, mut armor) = (100.0_f32, 50.0_f32);
    let dead = apply_damage_to_player(tourist, 250.0, &mut health, &mut armor);
    assert_eq!((health, armor, dead), (83.0, 17.0, false));

    // Serious is x2: a raw hit of 25 scales to the same 50.
    let serious = DifficultyTable::PC.get(Difficulty::Serious);
    let (mut health, mut armor) = (100.0_f32, 50.0_f32);
    let dead = apply_damage_to_player(serious, 25.0, &mut health, &mut armor);
    assert_eq!((health, armor, dead), (83.0, 17.0, false));

    // Normal is x1: unchanged.
    let normal = DifficultyTable::PC.get(Difficulty::Normal);
    let (mut health, mut armor) = (100.0_f32, 50.0_f32);
    let _ = apply_damage_to_player(normal, 50.0, &mut health, &mut armor);
    assert_eq!((health, armor), (83.0, 17.0));
}

// ---- registration -----------------------------------------------------------------------

#[test]
fn every_concrete_puppet_and_item_leaf_is_a_registered_class_of_its_family() {
    let mut classes = Classes::<SimpleWorld>::new();
    let game = register(&mut classes).unwrap();
    let registry = classes.registry();
    for name in PUPPET_LEAVES {
        let id = registry
            .class_id(name)
            .unwrap_or_else(|| panic!("{name} not registered"));
        assert!(registry.is_a(id, game.puppet), "{name} is a puppet");
    }
    for name in ITEM_LEAVES {
        let id = registry
            .class_id(name)
            .unwrap_or_else(|| panic!("{name} not registered"));
        assert!(registry.is_a(id, game.item), "{name} is an item");
    }
    assert!(registry.class_id("CWorldInfoEntity").is_some());
    assert!(registry.class_id("CChapterInfoEntity").is_some());
    assert!(registry.class_id("CStaticModelEntity").is_some());
}

// ---- spawning and the puppet damage roster --------------------------------------------------

#[test]
fn spawning_a_puppet_record_builds_its_damage_roster_entry_at_its_world_placement() {
    let mut world = GameplayWorld::new();
    let records = [puppet_record(7, 150, 200, 40, 50)];
    let report = world.spawn_records(&records);
    assert_eq!(report.unknown.len(), 0, "the class is registered");
    assert_eq!(world.puppet_count(), 1);

    let id = report.entities[0].1.unwrap();
    let puppet = world.puppet(id).expect("spawned as a puppet");
    assert_eq!(puppet.health, 150.0);
    assert_eq!(puppet.armor, 40.0);
    assert_eq!(puppet.alignment, Alignment::Evil);
    assert!(puppet.alive);
    assert_eq!(puppet.position, Vec3::new(1.0, 2.0, 3.0));
    assert_eq!(
        puppet.target_id(),
        TargetId(id.to_u64() + 1),
        "offset by one so it never collides with PLAYER_TARGET (0)"
    );
    assert_eq!(puppet.collider_id(), ColliderId(id.to_u64()));

    let colliders = world.colliders();
    assert_eq!(colliders.len(), 1);
    assert_eq!(colliders[0].position, puppet.position);
}

#[test]
fn a_puppet_s_params_path_and_model_transform_are_read_from_the_record() {
    let mut world = GameplayWorld::new();
    let record = puppet_record(9, 100, 100, 0, 0).member(
        "SPuppetEntity",
        "en_pppPuppetParams",
        RecordValue::File("Content/SeriousSam2/Databases/Puppets/Enemies/Kleer.ep".into()),
    );
    let report = world.spawn_records(&[record]);
    let id = report.entities[0].1.unwrap();
    let puppet = world.puppet(id).unwrap();
    assert_eq!(
        puppet.params_path.as_deref(),
        Some("Content/SeriousSam2/Databases/Puppets/Enemies/Kleer.ep")
    );
    assert_eq!(
        puppet.model_transform,
        Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0)),
        "no rotation in this record, so the matrix is a plain translation"
    );
    assert_eq!(world.alive_puppets().count(), 1);

    // A record with no parameter file at all (should not happen in the retail data,
    // `docs/re/wld-entities.md`) reads as `None`, not an empty string.
    let bare = puppet_record(10, 100, 100, 0, 0);
    let report = world.spawn_records(&[bare]);
    let id = report.entities[0].1.unwrap();
    assert_eq!(world.puppet(id).unwrap().params_path, None);
}

#[test]
fn an_unregistered_record_class_becomes_a_counted_placeholder_not_a_puppet() {
    let mut world = GameplayWorld::new();
    let records = [Record::new(1, "SomeFutureClassNobodyRegisteredYet")];
    let report = world.spawn_records(&records);
    assert_eq!(
        report.unknown.get("SomeFutureClassNobodyRegisteredYet"),
        Some(&1)
    );
    assert_eq!(world.puppet_count(), 0);
}

// ---- death: deferred destroy -----------------------------------------------------------------

#[test]
fn death_destroys_the_entity_once_synced_not_before() {
    let mut world = GameplayWorld::new();
    let records = [puppet_record(1, 10, 10, 0, 0)];
    world.spawn_records(&records);
    let before = world.model().world().len();

    {
        let mut targets = world.damage_targets_mut();
        assert_eq!(targets.len(), 1);
        targets[0].receive_damage(10.0, DamageType::from_raw(19));
    }
    assert_eq!(world.puppet_count(), 0, "dead, but not yet removed");
    assert_eq!(
        world.model().world().len(),
        before,
        "the entity is still there until synced"
    );

    let removed = world.sync_deaths();
    assert_eq!(removed, 1);
    assert_eq!(world.model().world().len(), before - 1);
    assert_eq!(world.colliders().len(), 0);
}

#[test]
fn the_first_ever_spawned_puppets_own_target_id_never_collides_with_the_player_s() {
    // The very first entity a fresh `EntityModel` spawns is index 0, generation 0, whose
    // `to_u64()` is exactly 0 — the same raw value as `PLAYER_TARGET` ([`crate::play`]). The `+
    // 1` offset in `spawn_records` must keep the two apart.
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(1, 100, 100, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    assert_eq!(
        id.to_u64(),
        0,
        "the first spawn in a fresh model is index 0, generation 0"
    );
    let puppet = world.puppet(id).unwrap();
    assert_ne!(puppet.target_id(), crate::play::PLAYER_TARGET);
}

// ---- chapter info / player starts (T09-006) ------------------------------------------------

#[test]
fn spawning_a_chapter_info_record_collects_its_start_health_and_armor() {
    let mut world = GameplayWorld::new();
    let records = [chapter_info_record(1, [10.0, 0.0, -5.0], 80, 25)];
    let report = world.spawn_records(&records);
    assert_eq!(report.unknown.len(), 0, "the class is registered");
    assert_eq!(world.puppet_count(), 0, "a chapter info is not a puppet");

    let starts = world.player_starts();
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].position, Vec3::new(10.0, 0.0, -5.0));
    assert_eq!(starts[0].start_health, 80.0);
    assert_eq!(starts[0].start_armor, 25.0);
}

#[test]
fn nearest_player_start_picks_the_closest_one() {
    let mut world = GameplayWorld::new();
    let records = [
        chapter_info_record(1, [0.0, 0.0, 0.0], 100, 0),
        chapter_info_record(2, [100.0, 0.0, 0.0], 50, 50),
    ];
    world.spawn_records(&records);
    let nearest = world
        .nearest_player_start(Vec3::new(90.0, 0.0, 0.0))
        .expect("two starts were spawned");
    assert_eq!((nearest.start_health, nearest.start_armor), (50.0, 50.0));

    let nearest = world
        .nearest_player_start(Vec3::new(1.0, 0.0, 0.0))
        .unwrap();
    assert_eq!((nearest.start_health, nearest.start_armor), (100.0, 0.0));
}

#[test]
fn without_a_chapter_info_entity_nearest_player_start_is_none() {
    let world = GameplayWorld::new();
    assert_eq!(world.nearest_player_start(Vec3::ZERO), None);
}

// ---- determinism -------------------------------------------------------------------------

#[test]
fn spawning_the_same_records_twice_gives_the_same_roster() {
    let records = [
        puppet_record(1, 100, 100, 20, 20),
        puppet_record(2, 80, 100, 0, 20),
    ];
    let mut a = GameplayWorld::new();
    a.spawn_records(&records);
    let mut b = GameplayWorld::new();
    b.spawn_records(&records);

    let mut ca = a.colliders();
    let mut cb = b.colliders();
    ca.sort_by_key(|c| c.id.0);
    cb.sort_by_key(|c| c.id.0);
    assert_eq!(ca.len(), 2);
    assert_eq!(ca, cb);
}
