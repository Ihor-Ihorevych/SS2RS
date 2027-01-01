use ss2_core::math::{Mat4, Vec3};
use ss2_physics::query::Shape;
use ss2_sim::{Record, RecordMember, RecordValue, Transform, World};

use crate::difficulty::{CoopScaling, Difficulty, DifficultyTable, Effective, Milli};
use crate::projectile::{DamageTarget, DamageType, TargetId};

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

fn item_record(id: u32, class: &str, position: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(position)),
        ..Record::new(id, class)
    }
    .member("CEntityProperties", "4", RecordValue::Text(class.into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
}

pub(super) fn puppet_record(
    id: u32,
    health: i64,
    health_max: i64,
    armor: i64,
    armor_max: i64,
) -> Record {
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
fn the_kill_sentinel_takes_the_health_and_leaves_the_armour() {
    let (mut health, mut armor) = (200.0_f32, 200.0_f32);
    assert!(apply_armor_split(2_147_483_647.0, &mut health, &mut armor));
    assert_eq!((health, armor), (0.0, 200.0));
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
    // Its hit volume is its hull, standing on its placement (T09-147).
    assert_eq!(
        colliders[0].position,
        puppet.position + Vec3::Y * (puppet.hull.top * 0.5)
    );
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

// ---- spawners (T09-018, `docs/re/mechanism-classes-spawners.md`/`spawner-state-machine.md`) ---

/// The counts and delays a [`spawner_record`] needs (grouped, like `PuppetRuntime`'s own
/// constructor elsewhere, so the builder below does not take nine positional arguments).
struct SpawnerSpec {
    ct_total: i64,
    ct_group: i64,
    delay_initial: f64,
    delay_single: f64,
    delay_group: f64,
    /// `en_fSpawneeDeathDelay` (`.23`) — only read by the maintain-group/respawn-by-group
    /// procedures (T09-074).
    delay_death: f64,
    limit_type: i64,
}

fn spawner_record(id: u32, position: [f32; 3], owner_id: u32, spec: SpawnerSpec) -> Record {
    Record {
        placement: Some(Transform::from_translation(position)),
        ..Record::new(id, "SSpawnerEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text(String::new()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SSpawnerEntity", "1", RecordValue::Int(spec.ct_group))
    .member("SSpawnerEntity", "2", RecordValue::Int(spec.ct_total))
    .member(
        "SSpawnerEntity",
        "3",
        RecordValue::Float(spec.delay_initial),
    )
    .member("SSpawnerEntity", "4", RecordValue::Float(spec.delay_single))
    .member("SSpawnerEntity", "5", RecordValue::Float(spec.delay_group))
    .member("SSpawnerEntity", "23", RecordValue::Float(spec.delay_death))
    .member("SSpawnerEntity", "120", RecordValue::Ref(Some(owner_id)))
    .member("SSpawnerEntity", "200", RecordValue::Int(spec.limit_type))
}

#[test]
fn a_spawner_is_recognised_with_its_owner_as_the_template() {
    let mut world = GameplayWorld::new();
    let spawner = spawner_record(
        100,
        [5.0, 0.0, 0.0],
        200,
        SpawnerSpec {
            ct_total: 4,
            ct_group: 2,
            delay_initial: 1.0,
            delay_single: 0.5,
            delay_group: 2.0,
            delay_death: 0.0,
            limit_type: 3,
        },
    );
    let template = puppet_record(200, 100, 100, 0, 0);
    let report = world.spawn_records(&[spawner, template]);
    assert_eq!(report.refused, 0);
    assert_eq!(world.spawner_count(), 1);
    // The owner record is itself a placed puppet (the retail data's own template entity: a
    // spawner's spawnee template is a world record). This hand-built one has no spawner link of
    // its own, so it is live; the retail data's templates carry that link and are dormant (see
    // `a_placed_puppet_a_spawner_owns_is_a_dormant_template_not_a_live_puppet`).
    assert_eq!(world.puppet_count(), 1);
}

#[test]
fn trigger_spawner_simple_refuses_an_unknown_or_already_running_spawner() {
    let mut world = GameplayWorld::new();
    let spawner = spawner_record(
        100,
        [5.0, 0.0, 0.0],
        200,
        SpawnerSpec {
            ct_total: 4,
            ct_group: 2,
            delay_initial: 1.0,
            delay_single: 0.5,
            delay_group: 2.0,
            delay_death: 0.0,
            limit_type: 3,
        },
    );
    let template = puppet_record(200, 100, 100, 0, 0);
    let report = world.spawn_records(&[spawner, template]);
    let spawner_id = report.entities[0].1.unwrap();
    let template_id = report.entities[1].1.unwrap();
    let effective = Effective::new(
        DifficultyTable::PC.get(Difficulty::Normal),
        &CoopScaling::NONE,
        1,
    )
    .unwrap();

    assert!(
        !world.trigger_spawner_simple(template_id, &effective),
        "the template entity is a puppet, not a spawner"
    );
    assert!(world.trigger_spawner_simple(spawner_id, &effective));
    assert!(
        !world.trigger_spawner_simple(spawner_id, &effective),
        "already running"
    );
}

#[test]
fn the_simple_procedure_matches_the_specs_own_test_vector() {
    // `spawner-state-machine.md` section 7 test vector 1: total 4, group 2, delays initial 1,
    // single 0.5, group 2 -> spawnees at 1.0, 1.5, 3.5, 4.0 s.
    let mut world = GameplayWorld::new();
    let spawner = spawner_record(
        100,
        [5.0, 1.0, -2.0],
        200,
        SpawnerSpec {
            ct_total: 4,
            ct_group: 2,
            delay_initial: 1.0,
            delay_single: 0.5,
            delay_group: 2.0,
            delay_death: 0.0,
            limit_type: 3,
        },
    );
    let template = puppet_record(200, 100, 100, 0, 0);
    let report = world.spawn_records(&[spawner, template]);
    let spawner_id = report.entities[0].1.unwrap();
    let before = world.puppet_count();

    let effective = Effective::new(
        DifficultyTable::PC.get(Difficulty::Normal),
        &CoopScaling::NONE,
        1,
    )
    .unwrap();
    assert!(world.trigger_spawner_simple(spawner_id, &effective));
    assert_eq!(world.running_spawner_count(), 1);

    // Each spawn comes three hops of `HOP_SECONDS` after its delay (`spawners` module docs: the
    // entry state, `StartSpawning`, the slot check), so the spec's 1.0, 1.5, 3.5, 4.0 s become:
    let hops = 3.0 * f64::from(HOP_SECONDS);
    let gaps = [1.0 + hops, 0.5 + hops, 2.0 + hops, 0.5 + hops];
    let mut spawn_times = Vec::new();
    for _ in 0..800 {
        let spawned = world.think_spawners(0.01);
        let now = world.spawner_time();
        for id in spawned {
            spawn_times.push(now);
            // Placement (module docs on `SpawnerSetup`): every copy appears at the spawner's own
            // position, not the template's own stored one.
            let puppet = world.puppet(id).expect("spawned as a puppet");
            assert_eq!(puppet.position, Vec3::new(5.0, 1.0, -2.0));
            assert_eq!(
                puppet.health, 100.0,
                "health carried over from the template"
            );
        }
    }
    assert_eq!(spawn_times.len(), 4);
    let mut at = 0.0;
    for (seen, gap) in spawn_times.iter().zip(gaps) {
        at += gap;
        assert!(
            (seen - at).abs() < 0.011,
            "spawn due at {at:.3} s, made by {seen:.3} s"
        );
    }
    assert_eq!(
        world.running_spawner_count(),
        0,
        "done after the 4th spawnee"
    );
    assert_eq!(world.puppet_count(), before + 4);
    assert_eq!(
        world.named_event_counts().get("SpawneeAvailable"),
        Some(&4),
        "the teleport-in effect, as a log (module docs on `think_spawners`)"
    );
}

/// Trigger a single spawner and run it to completion (at most `max_ticks` of `0.25` s each),
/// returning how many entities it made.
fn run_spawner_to_completion(
    world: &mut GameplayWorld,
    spawner: EntityId,
    effective: &Effective,
) -> usize {
    assert!(world.trigger_spawner_simple(spawner, effective));
    let mut spawned = 0;
    for _ in 0..200 {
        spawned += world.think_spawners(0.25).len();
        if world.running_spawner_count() == 0 {
            break;
        }
    }
    assert_eq!(
        world.running_spawner_count(),
        0,
        "finished within the budget"
    );
    spawned
}

#[test]
fn spawn_count_scales_by_difficulty_and_player_count_except_for_misc() {
    // Matches `difficulty_tests.rs`'s own `spawn_counts_scale_with_players_and_never_vanish`:
    // a count step of 500 (x1.5) per extra player, 2 players -> `spawn_count(4) == 6`.
    let coop = CoopScaling::new(Milli::ZERO, Milli::from_thousandths(500)).unwrap();
    let effective = Effective::new(DifficultyTable::PC.get(Difficulty::Normal), &coop, 2).unwrap();

    // "evil" (limit type 3): scaled, 4 -> 6.
    let mut evil_world = GameplayWorld::new();
    let evil = spawner_record(
        100,
        [0.0, 0.0, 0.0],
        200,
        SpawnerSpec {
            ct_total: 4,
            ct_group: 2,
            delay_initial: 0.0,
            delay_single: 0.1,
            delay_group: 0.0,
            delay_death: 0.0,
            limit_type: 3,
        },
    );
    let evil_template = puppet_record(200, 100, 100, 0, 0);
    let report = evil_world.spawn_records(&[evil, evil_template]);
    let evil_id = report.entities[0].1.unwrap();
    let before = evil_world.puppet_count();
    let spawned = run_spawner_to_completion(&mut evil_world, evil_id, &effective);
    assert_eq!(spawned, 6);
    assert_eq!(evil_world.puppet_count(), before + 6);

    // "misc" (limit type 4): `GetMultiplier` never scales it (`mechanism-classes-spawners.md`
    // section 6) — stays 4 regardless of the same co-op table and player count.
    let mut misc_world = GameplayWorld::new();
    let misc = spawner_record(
        101,
        [0.0, 0.0, 0.0],
        201,
        SpawnerSpec {
            ct_total: 4,
            ct_group: 2,
            delay_initial: 0.0,
            delay_single: 0.1,
            delay_group: 0.0,
            delay_death: 0.0,
            limit_type: 4,
        },
    );
    let misc_template = puppet_record(201, 100, 100, 0, 0);
    let report = misc_world.spawn_records(&[misc, misc_template]);
    let misc_id = report.entities[0].1.unwrap();
    let before = misc_world.puppet_count();
    let spawned = run_spawner_to_completion(&mut misc_world, misc_id, &effective);
    assert_eq!(spawned, 4, "misc is never scaled by the co-op multiplier");
    assert_eq!(misc_world.puppet_count(), before + 4);
}

#[test]
fn two_identical_spawners_produce_identical_spawn_sequences() {
    let effective = Effective::new(
        DifficultyTable::PC.get(Difficulty::Normal),
        &CoopScaling::NONE,
        1,
    )
    .unwrap();
    let run = || {
        let mut world = GameplayWorld::new();
        let spawner = spawner_record(
            100,
            [3.0, 0.0, -1.0],
            200,
            SpawnerSpec {
                ct_total: 5,
                ct_group: 1,
                delay_initial: 0.2,
                delay_single: 0.1,
                delay_group: 0.3,
                delay_death: 0.0,
                limit_type: 3,
            },
        );
        let template = puppet_record(200, 80, 80, 0, 0);
        let report = world.spawn_records(&[spawner, template]);
        let spawner_id = report.entities[0].1.unwrap();
        assert!(world.trigger_spawner_simple(spawner_id, &effective));
        let mut positions = Vec::new();
        for _ in 0..200 {
            for id in world.think_spawners(0.1) {
                positions.push(world.puppet(id).unwrap().position);
            }
            if world.running_spawner_count() == 0 {
                break;
            }
        }
        positions
    };
    let a = run();
    let b = run();
    assert_eq!(a.len(), 5);
    assert_eq!(a, b, "two fresh runs with the same setup spawn identically");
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

// ---- T09-074: the remaining spawner procedures (`docs/re/spawner-state-machine.md`) ----------

#[test]
fn the_maintain_group_procedure_matches_the_specs_own_test_vector() {
    // Section 7 test vector 2: total 6, group 2, delays initial 0, single 1, death 3 ->
    // spawnees at 0, 1 (the first group); the first dies at t = 10, so a refill is made at
    // 10 + 3 (death delay) + 1 (single delay) = 14 s.
    let mut world = GameplayWorld::new();
    let spawner = spawner_record(
        100,
        [0.0, 0.0, 0.0],
        200,
        SpawnerSpec {
            ct_total: 6,
            ct_group: 2,
            delay_initial: 0.0,
            delay_single: 1.0,
            delay_group: 2.0,
            delay_death: 3.0,
            limit_type: 3,
        },
    );
    let template = puppet_record(200, 100, 100, 0, 0);
    let report = world.spawn_records(&[spawner, template]);
    let spawner_id = report.entities[0].1.unwrap();
    let effective = Effective::new(
        DifficultyTable::PC.get(Difficulty::Normal),
        &CoopScaling::NONE,
        1,
    )
    .unwrap();
    assert!(world.trigger_spawner_maintain_group(spawner_id, &effective));
    assert!(
        !world.trigger_spawner_simple(spawner_id, &effective),
        "a different procedure is already running"
    );

    const DT: f32 = 0.25;
    let mut elapsed = 0.0_f32;
    let mut spawn_times = Vec::new();
    let mut spawned_ids = Vec::new();
    let mut credited = false;
    for _ in 0..200 {
        elapsed += DT;
        for id in world.think_spawners(DT) {
            spawn_times.push(elapsed);
            spawned_ids.push(id);
        }
        if !credited && elapsed >= 10.0 {
            credited = true;
            world.puppet_mut(spawned_ids[0]).unwrap().alive = false;
            world.sync_deaths();
        }
        if spawn_times.len() == 3 {
            break;
        }
    }
    assert_eq!(spawn_times.len(), 3, "{spawn_times:?}");
    // Every recorded time is an upper bound on the true instant, within one `DT` of it (the
    // discretised tick loop, not the spawner's own arithmetic, which runs in continuous
    // seconds): true instants 0, 1, 14.
    assert!((0.0..=DT).contains(&spawn_times[0]), "{spawn_times:?}");
    assert!(
        (1.0..=1.0 + DT).contains(&spawn_times[1]),
        "{spawn_times:?}"
    );
    assert!(
        (14.0..=14.0 + DT).contains(&spawn_times[2]),
        "death delay then single, in series: {spawn_times:?}"
    );
    assert_eq!(
        world.running_spawner_count(),
        1,
        "still short of the total of 6"
    );
}

#[test]
fn the_respawn_by_group_procedure_matches_the_specs_own_test_vector() {
    // Section 7 test vector 3: total 4, group 2, delays initial 0, single 0.5, group 2,
    // death 1 -> spawnees at 0, 0.5; both die (the second at t = 10), the third is made at
    // 10 + 1 (death delay) + 2 (group delay) = 13 s, the fourth at 13.5 s.
    let mut world = GameplayWorld::new();
    let spawner = spawner_record(
        100,
        [0.0, 0.0, 0.0],
        200,
        SpawnerSpec {
            ct_total: 4,
            ct_group: 2,
            delay_initial: 0.0,
            delay_single: 0.5,
            delay_group: 2.0,
            delay_death: 1.0,
            limit_type: 3,
        },
    );
    let template = puppet_record(200, 100, 100, 0, 0);
    let report = world.spawn_records(&[spawner, template]);
    let spawner_id = report.entities[0].1.unwrap();
    let effective = Effective::new(
        DifficultyTable::PC.get(Difficulty::Normal),
        &CoopScaling::NONE,
        1,
    )
    .unwrap();
    assert!(world.trigger_spawner_respawn_by_group(spawner_id, &effective));

    const DT: f32 = 0.25;
    let mut elapsed = 0.0_f32;
    let mut spawn_times = Vec::new();
    let mut spawned_ids = Vec::new();
    let mut credited_first = false;
    let mut credited_second = false;
    for _ in 0..200 {
        elapsed += DT;
        for id in world.think_spawners(DT) {
            spawn_times.push(elapsed);
            spawned_ids.push(id);
        }
        if !credited_first && spawn_times.len() >= 2 {
            credited_first = true;
            world.puppet_mut(spawned_ids[0]).unwrap().alive = false;
            world.sync_deaths();
        }
        if !credited_second && elapsed >= 10.0 {
            credited_second = true;
            world.puppet_mut(spawned_ids[1]).unwrap().alive = false;
            world.sync_deaths();
        }
        if spawn_times.len() == 4 {
            break;
        }
    }
    assert_eq!(spawn_times.len(), 4, "{spawn_times:?}");
    assert!((0.0..=DT).contains(&spawn_times[0]), "{spawn_times:?}");
    assert!(
        (0.5..=0.5 + DT).contains(&spawn_times[1]),
        "{spawn_times:?}"
    );
    assert!(
        (13.0..=13.0 + DT).contains(&spawn_times[2]),
        "death delay then group delay: {spawn_times:?}"
    );
    assert!(
        (13.5..=13.5 + DT).contains(&spawn_times[3]),
        "{spawn_times:?}"
    );
    assert_eq!(world.running_spawner_count(), 0, "done after the 4th");
}

#[test]
fn the_group_command_s_own_counter_matches_the_specs_own_test_vector() {
    // Section 4 test vector 4: `SpawnGroup` issued three times in a row on a spawner with
    // group 2, total 6 -> two members made per group; no further `SpawnGroup` is needed, and
    // the counter (`en_ctGroupsToSpawn`) returns to 0 after the third.
    let mut world = GameplayWorld::new();
    let spawner = spawner_record(
        100,
        [0.0, 0.0, 0.0],
        200,
        SpawnerSpec {
            ct_total: 6,
            ct_group: 2,
            delay_initial: 0.25,
            delay_single: 0.25,
            delay_group: 0.25,
            delay_death: 0.0,
            limit_type: 3,
        },
    );
    let template = puppet_record(200, 100, 100, 0, 0);
    let report = world.spawn_records(&[spawner, template]);
    let spawner_id = report.entities[0].1.unwrap();
    let effective = Effective::new(
        DifficultyTable::PC.get(Difficulty::Normal),
        &CoopScaling::NONE,
        1,
    )
    .unwrap();

    assert!(
        world.trigger_spawner_group(spawner_id, &effective),
        "the first call starts the procedure (groups to spawn 1)"
    );
    assert!(
        world.trigger_spawner_group(spawner_id, &effective),
        "the second call just queues another group"
    );
    assert!(
        world.trigger_spawner_group(spawner_id, &effective),
        "the third call too"
    );
    assert!(
        !world.trigger_spawner_maintain_group(spawner_id, &effective),
        "already running Group: a different kind is refused"
    );

    let mut spawned = 0;
    for _ in 0..200 {
        spawned += world.think_spawners(0.25).len();
        if world.running_spawner_count() == 0 {
            break;
        }
    }
    assert_eq!(
        spawned, 6,
        "three groups of two, no further SpawnGroup needed"
    );
    assert_eq!(
        world.running_spawner_count(),
        0,
        "the counter returns to 0 after the last group"
    );
}

#[test]
fn spawn_group_goes_idle_between_queued_groups_and_a_further_command_reactivates_it() {
    let mut world = GameplayWorld::new();
    let spawner = spawner_record(
        100,
        [0.0, 0.0, 0.0],
        200,
        SpawnerSpec {
            ct_total: 4,
            ct_group: 2,
            delay_initial: 0.25,
            delay_single: 0.25,
            delay_group: 0.25,
            delay_death: 0.0,
            limit_type: 3,
        },
    );
    let template = puppet_record(200, 100, 100, 0, 0);
    let report = world.spawn_records(&[spawner, template]);
    let spawner_id = report.entities[0].1.unwrap();
    let effective = Effective::new(
        DifficultyTable::PC.get(Difficulty::Normal),
        &CoopScaling::NONE,
        1,
    )
    .unwrap();

    assert!(world.trigger_spawner_group(spawner_id, &effective));
    let mut spawned = 0;
    for _ in 0..20 {
        spawned += world.think_spawners(0.25).len();
    }
    assert_eq!(
        spawned, 2,
        "idle after the one queued group; the total of 4 is not yet reached"
    );
    assert_eq!(world.running_spawner_count(), 1, "idle, not done");

    assert!(
        world.trigger_spawner_group(spawner_id, &effective),
        "reactivates the idle spawner"
    );
    for _ in 0..20 {
        spawned += world.think_spawners(0.25).len();
        if world.running_spawner_count() == 0 {
            break;
        }
    }
    assert_eq!(spawned, 4, "the second group completes the total");
    assert_eq!(world.running_spawner_count(), 0);
}

#[test]
fn spawn_one_makes_exactly_one_spawnee_at_once_and_is_remembered_as_the_last_spawned() {
    // Section 4: "no ammo test, no multiplier, no delay, no states" — and it works regardless
    // of whatever ticked procedure (if any) is already running.
    let mut world = GameplayWorld::new();
    let spawner = spawner_record(
        100,
        [1.0, 2.0, 3.0],
        200,
        SpawnerSpec {
            ct_total: 4,
            ct_group: 2,
            delay_initial: 100.0,
            delay_single: 100.0,
            delay_group: 100.0,
            delay_death: 100.0,
            limit_type: 3,
        },
    );
    let template = puppet_record(200, 50, 50, 0, 0);
    let report = world.spawn_records(&[spawner, template]);
    let spawner_id = report.entities[0].1.unwrap();

    assert_eq!(world.last_spawned(spawner_id), None);
    let id = world
        .trigger_spawner_spawn_one(spawner_id)
        .expect("spawns immediately, no delay");
    assert_eq!(world.puppet(id).unwrap().position, Vec3::new(1.0, 2.0, 3.0));
    assert_eq!(world.last_spawned(spawner_id), Some(id));
    assert_eq!(
        world.running_spawner_count(),
        0,
        "SpawnOne never starts a ticked procedure"
    );
    assert_eq!(world.named_event_counts().get("SpawneeAvailable"), Some(&1));

    let id2 = world
        .trigger_spawner_spawn_one(spawner_id)
        .expect("works again at once, with no state to block it");
    assert_ne!(id, id2);
    assert_eq!(world.last_spawned(spawner_id), Some(id2));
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
        targets[0].receive_damage(crate::projectile::DamageHit {
            impulse: None,
            amount: 10.0,
            damage_type: DamageType::from_raw(19),
            dealer: TargetId(0),
            direction: Vec3::ZERO,
            point: Vec3::ZERO,
        });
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
    // T06-030: its death cry waits for the app, once.
    let said = world.drain_sound_requests();
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].scheme_id, crate::world_sounds::DEATH_EVENT);
    assert!(world.drain_sound_requests().is_empty());
}

#[test]
fn a_puppet_killed_this_tick_still_reports_its_kill_score_until_synced() {
    // The kill is credited after the fatal hit marks the puppet dead but before `sync_deaths`
    // removes it; the lookup must still find it then, or every kill scores 0.
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(1, 10, 10, 0, 0)]);
    let id = report.entities[0].1.expect("the puppet spawned");
    world.puppet_mut(id).unwrap().kill_score = 250;
    let target = {
        let mut targets = world.damage_targets_mut();
        let target = targets[0].target_id();
        targets[0].receive_damage(crate::projectile::DamageHit {
            impulse: None,
            amount: 10.0,
            damage_type: DamageType::from_raw(19),
            dealer: TargetId(0),
            direction: Vec3::ZERO,
            point: Vec3::ZERO,
        });
        target
    };
    assert_eq!(world.puppet_count(), 0, "dead");
    assert_eq!(
        world.kill_score_of(target),
        250,
        "still credited before the sync"
    );
    world.sync_deaths();
    assert_eq!(world.kill_score_of(target), 0, "gone once synced");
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

// ---- level exit trigger (T09-025b) ---------------------------------------------------------

/// A chapter info whose own `"4"` member (`docs/re/mechanism-classes-world-info.md` section 2:
/// `en_strNextLevel`, "name not recovered" by the data's own naming pass) names a next level.
fn chapter_info_with_next_level(id: u32, position: [f32; 3], next_level: &str) -> Record {
    chapter_info_record(id, position, 100, 0).member(
        "CChapterInfoEntity",
        "4",
        RecordValue::Text(next_level.into()),
    )
}

#[test]
fn spawning_a_chapter_with_a_next_level_member_collects_it() {
    let mut world = GameplayWorld::new();
    world.spawn_records(&[chapter_info_with_next_level(
        1,
        [0.0, 0.0, 0.0],
        "Content/SeriousSam2/Levels/01_Mdigbo/1_2_ApproachingVillage/1_2_ApproachingVillage.wld",
    )]);
    assert_eq!(
        world.player_starts()[0].next_level.as_deref(),
        Some(
            "Content/SeriousSam2/Levels/01_Mdigbo/1_2_ApproachingVillage/1_2_ApproachingVillage.wld"
        )
    );
}

#[test]
fn an_ordinary_chapter_s_next_level_is_none() {
    let mut world = GameplayWorld::new();
    world.spawn_records(&[chapter_info_record(1, [0.0, 0.0, 0.0], 100, 0)]);
    assert_eq!(world.player_starts()[0].next_level, None);
}

#[test]
fn level_id_from_next_level_path_takes_the_wld_s_own_parent_folder() {
    assert_eq!(
        level_id_from_next_level_path(
            "Content/SeriousSam2/Levels/01_Mdigbo/1_2_ApproachingVillage/1_2_ApproachingVillage.wld"
        ),
        Some("1_2_approachingvillage".to_string())
    );
    // The one real level whose `.wld` file is not named like its own folder
    // (`docs/re/mechanism-classes-world-info.md`, `ss2_vfs::levels::discover_levels`'s own doc
    // comment): the folder's name is still the id, not the file's.
    assert_eq!(
        level_id_from_next_level_path(
            "Content/SeriousSam2/Levels/01_Mdigbo/1_5_City_Suburbs/1_5_Mdigbo_CitySuburbs.wld"
        ),
        Some("1_5_city_suburbs".to_string())
    );
    assert_eq!(level_id_from_next_level_path(""), None);
    assert_eq!(level_id_from_next_level_path("just_a_file.wld"), None);
}

// ---- T09-021: trigger areas and the gameplay event system --------------------------------

/// A `CDetectorAreaEntity` record (`crate::triggers` module docs): `target` is another record's
/// own `id` in the same spawn batch, resolved by the entity model like any other entity
/// reference; the primitive (`CDetectorAreaEntity.9`) is a sphere of `radius`, stored as its
/// diameter, exactly as `GameplayWorld::spawn_records`'s own `detector_shape_from_record` helper
/// reads it.
fn detector_record(
    id: u32,
    position: [f32; 3],
    target: Option<u32>,
    players_only: bool,
    custom: bool,
    radius: f32,
) -> Record {
    Record {
        placement: Some(Transform::from_translation(position)),
        ..Record::new(id, "CDetectorAreaEntity")
    }
    .member(
        "CEntityProperties",
        "4",
        RecordValue::Text("Detector".into()),
    )
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("CDetectorAreaProperties", "2", RecordValue::Ref(target))
    .member(
        "CDetectorAreaProperties",
        "3",
        RecordValue::Int(i64::from(players_only)),
    )
    .member(
        "CDetectorAreaProperties",
        "ep_bCustomEventDetectorArea",
        RecordValue::Int(i64::from(custom)),
    )
    .member(
        "CDetectorAreaEntity",
        "9",
        RecordValue::Struct(vec![
            // A sphere (type 0), whose stored size is its diameter.
            RecordMember::new("CPrimitiveDesc", "1", RecordValue::Int(0)),
            RecordMember::new(
                "CPrimitiveDesc",
                "2",
                RecordValue::Float(f64::from(radius) * 2.0),
            ),
            RecordMember::new("CPrimitiveDesc", "3", RecordValue::Float(0.0)),
            RecordMember::new("CPrimitiveDesc", "4", RecordValue::Float(0.0)),
        ]),
    )
}

/// T09-948: a player who is carried over a thin detector between two ticks has touched it; one
/// who is put on its other side has not.
#[test]
fn a_detector_passed_between_two_ticks_is_touched() {
    let woken = |from: f32, to: f32| {
        let mut world = GameplayWorld::new();
        world.spawn_records(&[detector_record(1, [0.0, 1.0, 0.0], None, true, false, 0.3)]);
        let at = |x: f32| Vec3::new(x, 0.0, 0.0);
        assert_eq!(world.think_triggers(0.1, at(from)), 0);
        world.think_triggers(0.1, at(to))
    };
    assert_eq!(woken(-2.0, 2.0), 1, "40 m/s in a frame of 0.1 s");
    assert_eq!(woken(-2.0, -1.5), 0, "not there yet");
    assert_eq!(woken(-20.0, 20.0), 0, "a teleport");
}

#[test]
fn spawning_a_detector_record_builds_a_trigger_area_at_its_placement_and_recorded_radius() {
    let mut world = GameplayWorld::new();
    world.spawn_records(&[detector_record(1, [10.0, 0.0, 0.0], None, true, false, 3.5)]);
    assert_eq!(world.trigger_area_count(), 1);
    let (_, area) = world.trigger_areas().next().unwrap();
    assert_eq!(area.position, Vec3::new(10.0, 0.0, 0.0));
    assert_eq!(area.radius, 3.5);
    assert!(area.players_only);
    assert!(!area.custom);
    assert_eq!(area.target, None);
}

/// A `CLocatorEntity`/`SLocatorEntity` record (T09-071, `docs/re/mechanism-classes-triggers.md`):
/// `ep_vStretch` as a `Vector3f` struct, same shape as `ss2_format_wld`'s own layout
/// (`entities.rs`'s `locator_stretch_from_record` module docs).
fn locator_record(id: u32, position: [f32; 3], stretch: [f32; 3], sphere: bool) -> Record {
    Record {
        placement: Some(Transform::from_translation(position)),
        ..Record::new(id, "SLocatorEntity")
    }
    .member(
        "CEntityProperties",
        "4",
        RecordValue::Text("Locator".into()),
    )
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member(
        "CLocatorProperties",
        "ep_bSphere",
        RecordValue::Int(i64::from(sphere)),
    )
    .member(
        "CLocatorProperties",
        "ep_vStretch",
        RecordValue::Struct(vec![
            RecordMember::new("Vector3f", "1", RecordValue::Float(stretch[0].into())),
            RecordMember::new("Vector3f", "2", RecordValue::Float(stretch[1].into())),
            RecordMember::new("Vector3f", "3", RecordValue::Float(stretch[2].into())),
        ]),
    )
}

#[test]
fn spawning_a_locator_record_builds_a_volume_at_its_placement_and_recorded_stretch() {
    let mut world = GameplayWorld::new();
    world.spawn_records(&[locator_record(1, [5.0, 0.0, 0.0], [2.0, 3.0, 4.0], false)]);
    let (_, vol) = world.locators().next().unwrap();
    assert_eq!(vol.position, Vec3::new(5.0, 0.0, 0.0));
    assert_eq!(vol.stretch, Vec3::new(2.0, 3.0, 4.0));
    assert!(!vol.sphere);
}

#[test]
fn is_inside_tests_a_box_locator_axis_by_axis_and_a_sphere_locator_by_distance() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[
        locator_record(1, [0.0, 0.0, 0.0], [4.0, 6.0, 8.0], false),
        locator_record(2, [0.0, 0.0, 0.0], [4.0, 0.0, 0.0], true),
    ]);
    let (box_id, sphere_id) = (report.entities[0].1.unwrap(), report.entities[1].1.unwrap());
    // Box: inside on every axis within half its stretch, outside past any one of them.
    assert_eq!(
        world.locator_is_inside(box_id, Vec3::new(1.9, 2.9, 3.9)),
        Some(true)
    );
    assert_eq!(
        world.locator_is_inside(box_id, Vec3::new(2.1, 0.0, 0.0)),
        Some(false)
    );
    // Sphere: by distance (radius 2, half the stretch's x), not per axis — this
    // point's own x (1.9) alone would pass an axis test, but its combined distance (about 2.15)
    // does not.
    assert_eq!(
        world.locator_is_inside(sphere_id, Vec3::new(1.0, 1.0, 1.0)),
        Some(true)
    );
    assert_eq!(
        world.locator_is_inside(sphere_id, Vec3::new(1.9, 1.0, 0.0)),
        Some(false)
    );
    assert_eq!(world.locator_is_inside(EntityId::NULL, Vec3::ZERO), None);
}

#[test]
fn is_inside_prefers_a_real_locator_over_the_trigger_area_fallback() {
    use crate::macros::MacroValue;

    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[locator_record(
        1,
        [0.0, 0.0, 0.0],
        [20.0, 20.0, 20.0],
        false,
    )]);
    let locator_id = report.entities[0].1.unwrap();
    // Far outside any plausible trigger-area radius this test would otherwise pick, but well
    // inside the locator's own 10-unit box — proves the locator path, not the fallback, answered.
    let far = world.sync_player(0, Vec3::new(8.0, 0.0, 0.0), true, 100.0);
    assert_eq!(
        world.call_macro_for_test(
            MacroValue::Entity(locator_id),
            "IsInside",
            &[MacroValue::Entity(far)]
        ),
        Some(MacroValue::Bool(true))
    );
}

#[test]
fn a_trigger_area_fires_on_player_entry_only() {
    let mut world = GameplayWorld::new();
    world.spawn_records(&[detector_record(
        1,
        [10.0, 0.0, 0.0],
        None,
        false,
        false,
        2.0,
    )]);
    assert_eq!(
        world.think_triggers(0.016, Vec3::new(0.0, 0.0, 0.0)),
        0,
        "far away: no entry"
    );
    assert_eq!(
        *world.named_event_counts().get("Activated").unwrap_or(&0),
        0
    );
    assert_eq!(
        world.think_triggers(0.016, Vec3::new(10.0, 0.0, 0.0)),
        1,
        "standing inside the volume fires it"
    );
    assert_eq!(*world.named_event_counts().get("Activated").unwrap(), 1);
}

#[test]
fn a_normal_mode_area_is_once_until_recharged() {
    let mut world = GameplayWorld::new();
    world.spawn_records(&[detector_record(1, [0.0, 0.0, 0.0], None, false, false, 2.0)]);
    let id = world.trigger_areas().next().unwrap().0;
    assert_eq!(world.think_triggers(0.016, Vec3::ZERO), 1);
    // Staying inside never fires again until recharged.
    assert_eq!(world.think_triggers(0.016, Vec3::ZERO), 0);
    assert_eq!(world.think_triggers(0.016, Vec3::ZERO), 0);
    assert!(world.recharge_trigger(id));
    assert_eq!(
        world.think_triggers(0.016, Vec3::ZERO),
        1,
        "multi via recharge"
    );
    assert_eq!(*world.named_event_counts().get("Activated").unwrap(), 2);
}

#[test]
fn a_custom_mode_area_fires_once_per_registered_entity_not_on_plain_entry() {
    let mut world = GameplayWorld::new();
    world.spawn_records(&[detector_record(1, [0.0, 0.0, 0.0], None, false, true, 2.0)]);
    let area = world.trigger_areas().next().unwrap().0;
    // Standing right on top of a custom-mode area never fires it (a different protocol).
    assert_eq!(world.think_triggers(0.016, Vec3::ZERO), 0);
    assert_eq!(
        *world
            .named_event_counts()
            .get("CustomDetection")
            .unwrap_or(&0),
        0
    );

    let toucher_a = ss2_sim::EntityId::new(100, 0);
    let toucher_b = ss2_sim::EntityId::new(101, 0);
    assert!(
        !world.touch_custom_detection(area, toucher_a),
        "not registered yet"
    );
    assert!(world.register_custom_detection(area, toucher_a));
    assert!(world.register_custom_detection(area, toucher_b));
    assert!(world.touch_custom_detection(area, toucher_a));
    assert!(
        !world.touch_custom_detection(area, toucher_a),
        "removed after its own first touch"
    );
    assert!(
        world.touch_custom_detection(area, toucher_b),
        "a second entity still fires"
    );
    assert_eq!(
        *world.named_event_counts().get("CustomDetection").unwrap(),
        2
    );
}

#[test]
fn a_detector_s_target_is_delivered_and_counted_by_its_own_class_not_yet_acted_on() {
    let mut world = GameplayWorld::new();
    // A target class nothing reacts to yet (a chapter, a door and a mover do: see
    // `a_detector_area_that_targets_a_chapter_activates_it`).
    world.spawn_records(&[
        item_record(1, "SHealthItemMEntity", [10.0, 0.0, 0.0]),
        detector_record(2, [10.0, 0.0, 0.0], Some(1), false, false, 2.0),
    ]);
    assert_eq!(world.think_triggers(0.016, Vec3::new(10.0, 0.0, 0.0)), 1);
    assert_eq!(
        *world
            .trigger_unsupported_targets()
            .get("SHealthItemMEntity")
            .unwrap(),
        1,
        "recognised by class, not acted on (module docs)"
    );
}

#[test]
fn a_delayed_send_is_drained_by_a_later_think_triggers_call_not_before() {
    let mut world = GameplayWorld::new();
    world.send_event_after(
        GameEvent::Named {
            name: "Later".to_string(),
            object: None,
        },
        0.5,
    );
    // Far away so no area activates; only the delayed send's own clock matters.
    let far = Vec3::new(10_000.0, 0.0, 0.0);
    for _ in 0..8 {
        world.think_triggers(0.05, far); // 8 * 0.05 = 0.4 s < 0.5 s
    }
    assert_eq!(*world.named_event_counts().get("Later").unwrap_or(&0), 0);
    world.think_triggers(0.2, far); // crosses 0.5 s
    assert_eq!(*world.named_event_counts().get("Later").unwrap(), 1);
}

#[test]
fn trigger_and_event_handling_is_deterministic() {
    fn run() -> (usize, std::collections::BTreeMap<String, usize>) {
        let mut world = GameplayWorld::new();
        world.spawn_records(&[
            chapter_info_record(1, [0.0, 0.0, 0.0], 100, 0),
            detector_record(2, [0.0, 0.0, 0.0], Some(1), false, false, 2.0),
        ]);
        world.send_event_after(
            GameEvent::Named {
                name: "Later".to_string(),
                object: None,
            },
            0.1,
        );
        let mut activations = 0;
        for _ in 0..10 {
            activations += world.think_triggers(1.0 / 60.0, Vec3::ZERO);
        }
        (activations, world.named_event_counts().clone())
    }
    assert_eq!(run(), run());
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

// ---- item pickups (T09-016) -----------------------------------------------------------------

use crate::items::PlayerPickups;
use crate::player_hull::PlayerHull;

/// A player standing at (`x`, 0, `z`).
fn standing(x: f32, z: f32) -> PlayerHull {
    PlayerHull::standing(Vec3::new(x, 0.0, z))
}
use crate::player::PlayerVitals;
use crate::weapon_data::AmmoKind;
use crate::weapon_switch::{AutoChangeWeapon, OwnedWeapons, PlayerWeapons};

fn no_weapons_player() -> PlayerWeapons {
    let vfs = ss2_vfs::MemoryVfs::from_files([]).unwrap();
    let mut cache = crate::weapon_data::WeaponDataCache::new(false);
    PlayerWeapons::new(
        OwnedWeapons::EMPTY,
        AutoChangeWeapon::Off,
        999,
        &mut cache,
        &vfs,
    )
}

#[test]
fn a_recognised_item_class_is_tracked_touched_and_removed_on_pickup() {
    let mut world = GameplayWorld::new();
    let record = item_record(1, "SHealthItemMEntity", [0.0, 0.0, 0.0]).member(
        "SBaseItemEntity",
        "en_strBodyPath",
        RecordValue::Text("Models/Items/Health.mdl".into()),
    );
    let report = world.spawn_records(&[record]);
    assert_eq!(report.unknown.len(), 0);
    assert_eq!(world.item_count(), 1);

    let mut vitals = PlayerVitals::spawn(50.0, 0.0);
    let mut pickups = PlayerPickups::new();
    let picked = world.collect_pickups(&standing(0.2, 0.0), &mut vitals, &mut pickups, None);
    assert_eq!(picked.len(), 1);
    // T06-030: its pickup sound is queued.
    let model = "Models/Items/Health.mdl".to_owned();
    assert_eq!(
        world.take_world_sounds(),
        [crate::world_sounds::WorldSound::PickedUp { model }]
    );
    assert_eq!(vitals.health(), 75.0, "health M heals 25");
    assert_eq!(world.item_count(), 0, "the item is gone once granted");
}

#[test]
fn an_item_out_of_touch_range_is_left_alone() {
    let mut world = GameplayWorld::new();
    world.spawn_records(&[item_record(1, "SHealthItemMEntity", [0.0, 0.0, 0.0])]);
    let mut vitals = PlayerVitals::spawn(50.0, 0.0);
    let mut pickups = PlayerPickups::new();
    let picked = world.collect_pickups(&standing(10.0, 0.0), &mut vitals, &mut pickups, None);
    assert!(picked.is_empty());
    assert_eq!(world.item_count(), 1);
    assert_eq!(vitals.health(), 50.0);
}

#[test]
fn touching_an_item_refused_at_the_cap_leaves_it_in_place() {
    let mut world = GameplayWorld::new();
    world.spawn_records(&[item_record(1, "SHealthItemMEntity", [0.0, 0.0, 0.0])]);
    let mut vitals = PlayerVitals::spawn(crate::player::MAX_HEALTH, 0.0);
    let mut pickups = PlayerPickups::new();
    let picked = world.collect_pickups(&standing(0.0, 0.0), &mut vitals, &mut pickups, None);
    assert!(picked.is_empty(), "already at the health cap");
    assert_eq!(world.item_count(), 1, "refused, not removed");
}

#[test]
fn collect_pickups_does_nothing_while_the_player_is_dead() {
    let mut world = GameplayWorld::new();
    world.spawn_records(&[item_record(1, "STreasureItemSEntity", [0.0, 0.0, 0.0])]);
    let mut vitals = PlayerVitals::spawn(10.0, 0.0);
    let dead = vitals.apply_damage(DifficultyTable::PC.get(Difficulty::Normal), 999.0);
    assert!(dead);
    let mut pickups = PlayerPickups::new();
    let picked = world.collect_pickups(&standing(0.0, 0.0), &mut vitals, &mut pickups, None);
    assert!(
        picked.is_empty(),
        "a dead player's hull touches nothing (rule 1)"
    );
    assert_eq!(world.item_count(), 1);
}

#[test]
fn an_ammo_pickup_waits_for_a_weapons_argument_then_applies() {
    let mut world = GameplayWorld::new();
    world.spawn_records(&[item_record(1, "SRocketsItemEntity", [0.0, 0.0, 0.0])]);
    let mut vitals = PlayerVitals::spawn(100.0, 0.0);
    let mut pickups = PlayerPickups::new();

    let picked = world.collect_pickups(&standing(0.0, 0.0), &mut vitals, &mut pickups, None);
    assert!(picked.is_empty(), "no PlayerWeapons supplied yet");
    assert_eq!(world.item_count(), 1, "left in the world, not refused");

    let mut weapons = no_weapons_player();
    let picked = world.collect_pickups(
        &standing(0.0, 0.0),
        &mut vitals,
        &mut pickups,
        Some(&mut weapons),
    );
    assert_eq!(picked.len(), 1);
    assert_eq!(weapons.ammo().count(AmmoKind::Rockets), 8);
    assert_eq!(world.item_count(), 0);
}

#[test]
fn a_weapon_pickup_grants_the_weapon_and_removes_the_item() {
    let mut world = GameplayWorld::new();
    world.spawn_records(&[item_record(1, "SUziItemEntity", [0.0, 0.0, 0.0])]);
    let mut vitals = PlayerVitals::spawn(100.0, 0.0);
    let mut pickups = PlayerPickups::new();
    let mut weapons = no_weapons_player();
    let picked = world.collect_pickups(
        &standing(0.0, 0.0),
        &mut vitals,
        &mut pickups,
        Some(&mut weapons),
    );
    assert_eq!(picked.len(), 1);
    assert!(weapons.owned().contains(4));
    assert_eq!(weapons.ammo().count(AmmoKind::Bullets), 100);
    assert_eq!(world.item_count(), 0);
}

#[test]
fn collecting_pickups_from_the_same_spawn_twice_is_deterministic() {
    let records = [
        item_record(1, "SHealthItemMEntity", [0.0, 0.0, 0.0]),
        item_record(2, "SArmorItemSEntity", [0.0, 0.0, 0.0]),
        item_record(3, "SRocketsItemEntity", [0.0, 0.0, 0.0]),
        item_record(4, "SUziItemEntity", [0.0, 0.0, 0.0]),
    ];
    let run = || {
        let mut world = GameplayWorld::new();
        world.spawn_records(&records);
        let mut vitals = PlayerVitals::spawn(50.0, 10.0);
        let mut pickups = PlayerPickups::new();
        let mut weapons = no_weapons_player();
        let picked = world.collect_pickups(
            &standing(0.0, 0.0),
            &mut vitals,
            &mut pickups,
            Some(&mut weapons),
        );
        (
            picked.len(),
            vitals.health(),
            vitals.armor(),
            pickups.score(),
            weapons.ammo().count(AmmoKind::Rockets),
            weapons.owned().contains(4),
            world.item_count(),
        )
    };
    assert_eq!(run(), run());
}

/// Data-gated (`ss2_testkit::require_game_data!()`, skips cleanly without `SS2_DATA_DIR`):
/// counts how many of Branchester's placed items this slice recognises, per family, and prints
/// them for a human to compare against `docs/re/item-classes-vitals.md`/
/// `item-classes-ammo-weapons.md`'s own per-class tables.
#[test]
fn branchester_s_items_are_spawned_and_counted_per_kind() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    let level = levels
        .iter()
        .find(|l| l.id == "2_3_branchester")
        .expect("2_3_branchester is in the retail install");
    let wld_bytes = vfs.read(&level.wld).unwrap();
    let mut world = GameplayWorld::new();
    world.spawn_level(&wld_bytes).unwrap();

    let mut health = 0u32;
    let mut armor = 0u32;
    let mut treasure = 0u32;
    let mut life = 0u32;
    let mut powerup = 0u32;
    let mut key = 0u32;
    let mut ammo = 0u32;
    let mut weapon = 0u32;
    let mut repair = 0u32;
    for effect in world.item_effects() {
        match effect {
            crate::items::ItemEffect::Health { .. } => health += 1,
            crate::items::ItemEffect::Armor { .. } => armor += 1,
            crate::items::ItemEffect::Treasure { .. } => treasure += 1,
            crate::items::ItemEffect::Life => life += 1,
            crate::items::ItemEffect::PowerUp(_) => powerup += 1,
            crate::items::ItemEffect::Key => key += 1,
            crate::items::ItemEffect::Repair { .. } => repair += 1,
            crate::items::ItemEffect::Ammo { .. } | crate::items::ItemEffect::AmmoPack { .. } => {
                ammo += 1
            }
            crate::items::ItemEffect::Weapon { .. }
            | crate::items::ItemEffect::ComboWeapons { .. } => weapon += 1,
        }
    }
    eprintln!(
        "2_3_branchester items: health={health} armor={armor} treasure={treasure} life={life} \
         powerup={powerup} key={key} ammo={ammo} weapon={weapon} repair={repair} total={}",
        world.item_count()
    );
    assert!(
        world.item_count() > 0,
        "the level has no recognised items at all"
    );
}

/// Data-gated: every one of Branchester's 21 recognised items resolves a model path straight off
/// its own record (T09-061, `ItemRuntime::model_path`: `en_strBodyPath` is set in all 2,730
/// placed items of the retail data, `docs/re/wld-entity-schema.md`).
#[test]
fn branchester_s_recognised_items_resolve_a_model_path() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    let level = levels
        .iter()
        .find(|l| l.id == "2_3_branchester")
        .expect("2_3_branchester is in the retail install");
    let wld_bytes = vfs.read(&level.wld).unwrap();
    let mut world = GameplayWorld::new();
    world.spawn_level(&wld_bytes).unwrap();

    let total = world.item_count();
    let resolved = world
        .alive_items()
        .filter(|i| i.model_path.is_some())
        .count();
    eprintln!("2_3_branchester: {resolved}/{total} recognised items resolve a model path");
    assert!(total > 0, "the level has no recognised items at all");
    assert_eq!(
        resolved, total,
        "every recognised item's own record should name a model path"
    );
}

// ---- T09-048: per-enemy attack richness -------------------------------------------------------

use crate::ai::AttackKind;
use crate::enemy_attacks::{EnemyAttackProfile, MeleeAttack, ShootAttack};
use crate::projectile::{Pair, ProjectileClass};
use ss2_physics::query::QueryWorld;

fn no_gravity_projectile(direct_damage: f32) -> ProjectileClass {
    ProjectileClass {
        push: None,
        shot_down: Default::default(),
        piercing: Default::default(),
        body: crate::free_body::Surface::DEFAULT,
        source: crate::combat_fx::ProjectileSource::NONE,
        falls_under_gravity: false,
        mass: 0.0,
        homing: false,
        add_shooter_velocity: false,
        horizontal_launch: false,
        flying_speed: 50.0,
        life_time: 5.0,
        ignore_launcher_period: 0.0,
        dont_explode_period: 0.0,
        explodes_on_first_touch: true,
        explodes_on_puppets: true,
        direct_damage: Pair::flat(direct_damage),
        area_damage: Pair::flat(0.0),
        damage_hotspot: Pair::flat(0.0),
        damage_falloff: Pair::flat(0.0),
        damage_type: DamageType::Unset,
        range_damage_owner_multiplier: 1.0,
        direct_damage_owner_multiplier: 1.0,
        stop_seeking_distance: 0.0,
        seeking_angular_velocity_deg: 0.0,
        min_power_seeking_ratio: 0.0,
        seek: crate::projectile::SeekParams::default(),
    }
}

/// A resolved profile with both a melee record (range 3) and a shoot record (always available,
/// `MIN_SHOOT_COOLDOWN`'s own floor pacing) — `enemy-runtime-behavior.md` section 1's own worked
/// examples all have exactly this shape (a melee band plus a behavior-wide shot).
fn melee_and_shoot_profile() -> EnemyAttackProfile {
    EnemyAttackProfile {
        chase_speed: 0.0,
        melee: Some(MeleeAttack {
            range: 3.0,
            damage: 15.0,
        }),
        shoot: Some(ShootAttack {
            start_distance: -1.0,
            wait_before: 0.0,
            aim_time: 0.0,
            wait_after: 0.0,
            blast_count: 1,
            projectile: Some(no_gravity_projectile(40.0)),
            bullets: None,
        }),
        knockout: None,
    }
}

/// T09-048's own "chosen band/selection rule" (`crate::enemy_attacks` module docs): melee inside
/// its own range for a melee-capable enemy; a shoot-only enemy (no melee record at all) gets a
/// real ranged attack instead, within its own process's gate — the fresh `AiState` fires at once
/// (no cooldown debt), so each case is checked on the very first `think_ai` call.
#[test]
fn melee_fires_for_a_melee_capable_enemy_and_shoot_for_a_shoot_only_one() {
    let physics = QueryWorld::new();
    let profile = AiProfile::default();

    // A melee-capable enemy that is also within its own melee radius (`crate::ai::band_lookup`
    // resolves the narrower, melee, band at this distance — module docs on `crate::enemy_attacks`
    // "T09-042 update").
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(200, 100, 100, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().position = Vec3::new(0.0, 0.0, 0.0);
    world.puppet_mut(id).unwrap().attack = Some(melee_and_shoot_profile());
    let close = [Vec3::new(2.0, 0.0, 0.0)]; // inside the 3 m melee range
    world.wait_out_reaction_delay(&physics, &close, &profile);
    let attacks = world.think_ai(&physics, &close, &profile, 1.0 / 60.0);
    assert_eq!(attacks.len(), 1);
    assert_eq!(
        attacks[0].kind,
        AttackKind::Melee { damage: 15.0 },
        "2 m is inside the melee blast's own radius"
    );

    // A shoot-only enemy (no melee record: a flyer or a turret, `enemy-runtime-tables.md`'s
    // `harpy`/`kungfumaster`): its own `engage_range` is the shoot process's own gate distance.
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(201, 100, 100, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().position = Vec3::new(0.0, 0.0, 0.0);
    world.puppet_mut(id).unwrap().attack = Some(EnemyAttackProfile {
        melee: None,
        ..melee_and_shoot_profile()
    });
    let far = [Vec3::new(15.0, 0.0, 0.0)]; // well past where any melee range would be
    world.wait_out_reaction_delay(&physics, &far, &profile);
    let attacks = world.think_ai(&physics, &far, &profile, 1.0 / 60.0);
    assert_eq!(attacks.len(), 1);
    match attacks[0].kind {
        AttackKind::Shoot {
            blast_count,
            projectile,
        } => {
            assert_eq!(blast_count, 1);
            assert_eq!(projectile.direct_damage.at_zero, 40.0);
        }
        other => panic!("expected a shot from a shoot-only enemy, got {other:?}"),
    }
}

/// A puppet whose own record never resolved (`PuppetRuntime::attack` stays `None`) keeps
/// T09-041's exact old behaviour: always the one shared profile's melee numbers.
#[test]
fn an_unresolved_puppet_keeps_the_shared_fallback_profile() {
    let physics = QueryWorld::new();
    let profile = AiProfile {
        attack_damage: 99.0,
        ..AiProfile::default()
    };
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(201, 100, 100, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().position = Vec3::new(0.0, 0.0, 0.0);
    assert!(world.puppet(id).unwrap().attack.is_none());

    let close = [Vec3::new(1.0, 0.0, 0.0)];
    world.wait_out_reaction_delay(&physics, &close, &profile);
    let attacks = world.think_ai(&physics, &close, &profile, 1.0 / 60.0);
    assert_eq!(attacks.len(), 1);
    assert_eq!(attacks[0].kind, AttackKind::Melee { damage: 99.0 });
}

/// Determinism (module docs on `crate::enemy_attacks`): a resolved melee+shoot profile run
/// through several ticks of chasing and attacking gives an identical trace of attack kinds every
/// time.
#[test]
fn attack_kind_selection_is_deterministic() {
    let run = || {
        let physics = QueryWorld::new();
        let profile = AiProfile::default();
        let mut world = GameplayWorld::new();
        let report = world.spawn_records(&[puppet_record(202, 100, 100, 0, 0)]);
        let id = report.entities[0].1.unwrap();
        world.puppet_mut(id).unwrap().position = Vec3::new(0.0, 0.0, -10.0);
        world.puppet_mut(id).unwrap().attack = Some(EnemyAttackProfile {
            chase_speed: 8.0,
            ..melee_and_shoot_profile()
        });
        let target = [Vec3::new(0.0, 0.0, 0.0)];
        let mut kinds = Vec::new();
        for _ in 0..180 {
            let attacks = world.think_ai(&physics, &target, &profile, 1.0 / 60.0);
            kinds.extend(attacks.iter().map(|a| a.kind));
        }
        kinds
    };
    assert_eq!(run(), run(), "identical input must give an identical trace");
}

// ---- T09-042: blackboard & band lookup, through `think_ai` ------------------------------------

fn wall_at(z: f32) -> QueryWorld {
    use ss2_physics::query::PhysMaterialId;
    use ss2_physics::spatial::TriMesh;
    let v = [
        Vec3::new(-50.0, -50.0, z),
        Vec3::new(50.0, -50.0, z),
        Vec3::new(50.0, 50.0, z),
        Vec3::new(-50.0, 50.0, z),
    ];
    let mut w = QueryWorld::new();
    w.set_static(
        TriMesh::new(&v, &[0, 1, 2, 0, 2, 3]).unwrap(),
        vec![PhysMaterialId(0); 2],
    )
    .unwrap();
    w
}

/// The blackboard itself updates on sight and on losing sight (module docs: "the blackboard and
/// band lookup"), driven end-to-end through [`GameplayWorld::think_ai`] rather than
/// [`crate::ai::Blackboard`] directly (that is `ai.rs`'s own unit tests' job).
#[test]
fn the_blackboard_updates_on_sight_and_on_losing_sight_through_think_ai() {
    let open = QueryWorld::new();
    let blocked = wall_at(-5.0); // between the puppet (z=0) and the target (z=-20)
    let profile = AiProfile::default();
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(210, 100, 100, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().position = Vec3::new(0.0, 0.0, 0.0);
    let target = [Vec3::new(0.0, 0.0, -20.0)];

    world.wait_out_reaction_delay(&open, &target, &profile);
    world.think_ai(&open, &target, &profile, 1.0 / 60.0);
    let bb = world.puppet(id).unwrap().blackboard;
    assert_eq!(
        bb.foe,
        Some(crate::foe::Foe::Player(0)),
        "seen: the foe handle is recorded"
    );
    assert!(bb.foe_seen_on_last_test);
    assert_eq!(bb.foe_last_seen, target[0]);

    world.think_ai(&blocked, &target, &profile, 1.0 / 60.0);
    let bb = world.puppet(id).unwrap().blackboard;
    assert_eq!(
        bb.foe,
        Some(crate::foe::Foe::Player(0)),
        "losing sight does not drop the foe at once"
    );
    assert!(
        !bb.foe_seen_on_last_test,
        "the wall blocks this tick's line of sight"
    );
    assert_eq!(
        bb.foe_last_seen, target[0],
        "the last-seen position is kept, not cleared"
    );
}

/// Once the foe drops out of sight the puppet keeps walking towards its last-seen position
/// instead of freezing in place (module docs: "the move to the last-seen position").
#[test]
fn losing_sight_moves_the_puppet_toward_the_last_seen_position_instead_of_freezing() {
    let open = QueryWorld::new();
    let blocked = wall_at(-5.0);
    let profile = AiProfile::default();
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(211, 100, 100, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().position = Vec3::new(0.0, 0.0, 0.0);
    let target = [Vec3::new(0.0, 0.0, -20.0)];
    let dt = 1.0 / 60.0;

    world.wait_out_reaction_delay(&open, &target, &profile);
    world.think_ai(&open, &target, &profile, dt); // first tick: seen, starts chasing
    let after_seen = world.puppet(id).unwrap().position;
    assert!(
        after_seen.z < 0.0,
        "the first tick already started closing the distance"
    );

    // Every following tick is blocked: the puppet must keep approaching the *last-seen* point
    // (z = -20), never freezing at `after_seen`.
    for _ in 0..30 {
        world.think_ai(&blocked, &target, &profile, dt);
    }
    let later = world.puppet(id).unwrap().position;
    assert!(
        later.z < after_seen.z,
        "still closing in on the last-seen position while out of sight: {after_seen:?} -> {later:?}"
    );
    assert_eq!(
        world.puppet(id).unwrap().ai.phase,
        crate::ai::AiPhase::Chase,
        "not yet forgotten: still chasing the last-seen point"
    );
}

/// `crate::ai::FOE_FORGET_TIME` (60 s) after the foe was last seen, the puppet gives it up and
/// returns to idle (module docs: "... then returns to idle after the spec's time").
#[test]
fn the_puppet_forgets_the_foe_and_returns_to_idle_after_the_60_second_timeout() {
    let open = QueryWorld::new();
    // Just short of the target (z = -20), not short of the puppet's own stopping point (T09-043:
    // once within the melee band, `crate::movers::MoverKind::DontMove` freezes it a tick's own
    // step or so short of 3 m — the puppet must never walk past this plane, or the wall would
    // stop blocking line of sight to a target now on the *near* side of it).
    let blocked = wall_at(-19.5);
    let profile = AiProfile::default();
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(212, 100, 100, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().position = Vec3::new(0.0, 0.0, 0.0);
    let target = [Vec3::new(0.0, 0.0, -20.0)];
    // T09-043: a 1 s `dt` (the old hard-coded chase's own test value) made `CMCTowardsFoe` (which
    // aims at the foe's own position, not at `engage_range`, module docs on `crate::ai::step`)
    // overshoot clean through the melee band and the wall in a single tick; a realistic, smaller
    // `dt` keeps each tick's own overshoot past the band edge well under 1 m, same as a real
    // move period would.
    let dt = 0.1;

    world.wait_out_reaction_delay(&open, &target, &profile);
    world.think_ai(&open, &target, &profile, dt); // seen once, fixes `last_seen_at`
    assert_eq!(
        world.puppet(id).unwrap().blackboard.foe,
        Some(crate::foe::Foe::Player(0))
    );

    // Further blocked ticks: enough to (a) close in on the melee band and freeze there well
    // short of the wall, and (b) accumulate past `crate::ai::FOE_FORGET_TIME` (60 s) since it
    // was last seen.
    for _ in 0..610 {
        world.think_ai(&blocked, &target, &profile, dt);
    }
    let bb = world.puppet(id).unwrap().blackboard;
    assert_eq!(bb.foe, None, "forgotten after the timeout");
    assert_eq!(bb.band, None);
    assert_eq!(bb.mover_reason, crate::ai::MoverReason::None);
    assert_eq!(
        world.puppet(id).unwrap().ai.phase,
        crate::ai::AiPhase::Idle,
        "no foe at all now: back to idle"
    );
}

/// The two-band melee/shoot lookup (`crate::ai::band_lookup`, module docs: "T09-042 update")
/// drives the attack choice deterministically, end to end, across a chase that starts beyond
/// both bands and ends inside the narrower one.
#[test]
fn band_lookup_driven_attack_selection_is_deterministic_through_think_ai() {
    let run = || {
        let physics = QueryWorld::new();
        let profile = AiProfile::default();
        let mut world = GameplayWorld::new();
        let report = world.spawn_records(&[puppet_record(213, 100, 100, 0, 0)]);
        let id = report.entities[0].1.unwrap();
        world.puppet_mut(id).unwrap().position = Vec3::new(0.0, 0.0, -30.0);
        world.puppet_mut(id).unwrap().attack = Some(EnemyAttackProfile {
            chase_speed: 8.0,
            ..melee_and_shoot_profile()
        });
        let target = [Vec3::new(0.0, 0.0, 0.0)];
        let mut kinds = Vec::new();
        for _ in 0..240 {
            let attacks = world.think_ai(&physics, &target, &profile, 1.0 / 60.0);
            kinds.extend(attacks.iter().map(|a| a.kind));
        }
        kinds
    };
    assert_eq!(run(), run(), "identical input must give an identical trace");
}

/// T09-044: an attack think point goes through the brain's own action selection
/// (`crate::action_select`), drawing from the puppet's own random stream — created lazily on the
/// first think point, keyed by the entity id, so it exists after an attack and not before one, and
/// two identical worlds hold identical streams.
#[test]
fn an_attack_think_point_draws_from_the_puppets_own_selection_stream() {
    let run = || {
        let physics = QueryWorld::new();
        let profile = AiProfile::default();
        let mut world = GameplayWorld::new();
        let report = world.spawn_records(&[puppet_record(214, 100, 100, 0, 0)]);
        let id = report.entities[0].1.unwrap();
        world.puppet_mut(id).unwrap().position = Vec3::new(0.0, 0.0, 0.0);
        world.puppet_mut(id).unwrap().attack = Some(melee_and_shoot_profile());
        // Far away and unseen at first: no think point yet, no stream.
        assert!(world.puppet(id).unwrap().blackboard.action_rng.is_none());
        let close = [Vec3::new(2.0, 0.0, 0.0)];
        world.wait_out_reaction_delay(&physics, &close, &profile);
        let attacks = world.think_ai(&physics, &close, &profile, 1.0 / 60.0);
        assert_eq!(
            attacks.len(),
            1,
            "a single weight-1 action is chosen with certainty"
        );
        world.puppet(id).unwrap().blackboard.action_rng
    };
    let (a, b) = (run(), run());
    assert!(a.is_some(), "the think point created the stream");
    assert_eq!(a, b, "same entity, same seed, same stream state");
}

// ---- T07-051: nav-mesh routing through `think_ai` ---------------------------------------------

/// A short wall (`behind a wall`, module docs on `crate::entities::nav_movement_target`): a quad
/// spanning `x` in `[-5, 5]` at `z`, from `y = -0.1` to `y = 0.3` — low enough that the sight ray
/// (cast from the puppet's raised eye down to the target's ground position) clears over it, but
/// square in the puppet's own ground-level straight walking line, so [`ray_hit`] still calls it
/// blocked. A real low wall/railing is exactly this shape.
fn short_wall_at(z: f32) -> QueryWorld {
    use ss2_physics::query::PhysMaterialId;
    use ss2_physics::spatial::TriMesh;
    let v = [
        Vec3::new(-5.0, -0.1, z),
        Vec3::new(5.0, -0.1, z),
        Vec3::new(5.0, 0.3, z),
        Vec3::new(-5.0, 0.3, z),
    ];
    let mut w = QueryWorld::new();
    w.set_static(
        TriMesh::new(&v, &[0, 1, 2, 0, 2, 3]).unwrap(),
        vec![PhysMaterialId(0); 2],
    )
    .unwrap();
    w
}

/// A nav mesh around the wall's own footprint (`x` in `[-5, 5)`, `z` in `[-1, 0)`, matching
/// [`short_wall_at`]): two side nodes (`west`/`east`, the full `z` range, `x` outside `[-5, 5)`)
/// flank a `north` node (the puppet's own side, `z >= 0`) and a `south` node (the target's side,
/// `z < -1`) — the only way from north to south goes sideways through west or east, around the
/// wall, never straight through its gap.
fn nav_mesh_around_a_wall() -> ss2_world::nav::NavMesh {
    use ss2_world::nav::{NavDirection, NavLink, NavMesh, NavNode};
    let link = |target: u32, direction: NavDirection, x: f32, z: f32| NavLink {
        target,
        direction,
        height: 0.0,
        point: Vec3::new(x, 0.0, z),
    };
    let flat = |x: i32, z: i32, width: u16, depth: u16, links: Vec<NavLink>| NavNode {
        x,
        z,
        width,
        depth,
        plane: [0.0, 0.0, 0.0],
        links,
    };
    // Node indices: 0 = west, 1 = east, 2 = south (target's side), 3 = north (puppet's side).
    NavMesh {
        nodes: vec![
            flat(
                -50,
                -50,
                45,
                100,
                vec![
                    link(2, NavDirection::PlusX, -5.0, -25.5),
                    link(3, NavDirection::PlusX, -5.0, 25.0),
                ],
            ),
            flat(
                5,
                -50,
                45,
                100,
                vec![
                    link(2, NavDirection::MinusX, 5.0, -25.5),
                    link(3, NavDirection::MinusX, 5.0, 25.0),
                ],
            ),
            flat(
                -5,
                -50,
                10,
                49,
                vec![
                    link(0, NavDirection::MinusX, -5.0, -25.5),
                    link(1, NavDirection::PlusX, 5.0, -25.5),
                ],
            ),
            flat(
                -5,
                0,
                10,
                50,
                vec![
                    link(0, NavDirection::MinusX, -5.0, 25.0),
                    link(1, NavDirection::PlusX, 5.0, 25.0),
                ],
            ),
        ],
    }
}

/// With no nav mesh, `crate::entities::nav_movement_target` never overrides the mover's goal
/// (module docs: "falls back to the straight line exactly as before") — this AI layer has no
/// collision response of its own (`crate::movers` module docs: "a blocked line is simply walked
/// into"), so a puppet with no nav mesh walks straight through the wall's own footprint
/// (`x` close to `0`) rather than detouring around it.
#[test]
fn without_a_nav_mesh_a_puppet_walks_straight_through_the_walls_own_footprint() {
    let physics = short_wall_at(-0.5);
    let profile = AiProfile::default();
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(220, 100, 100, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().position = Vec3::new(0.0, 0.0, 1.0);
    let target = [Vec3::new(0.0, 0.0, -20.0)];
    let dt = 1.0 / 60.0;
    let mut min_abs_x_in_the_gap_band: f32 = f32::MAX;
    for _ in 0..600 {
        world.think_ai(&physics, &target, &profile, dt);
        let pos = world.puppet(id).unwrap().position;
        if (-3.0..2.0).contains(&pos.z) {
            min_abs_x_in_the_gap_band = min_abs_x_in_the_gap_band.min(pos.x.abs());
        }
    }
    assert!(
        min_abs_x_in_the_gap_band < 0.5,
        "never walked through the wall's own x range near the gap: {min_abs_x_in_the_gap_band}"
    );
}

/// With a usable nav mesh around the wall (T07-051), the same puppet detours sideways through
/// the open flanking nodes while crossing the wall's own `z` band, then reaches the target on
/// the far side — even though the straight line (and so the old, pre-T07-051 behaviour) stays
/// blocked the whole way.
#[test]
fn a_puppet_behind_a_low_wall_reaches_the_player_via_the_nav_mesh() {
    let physics = short_wall_at(-0.5);
    let profile = AiProfile::default();
    let mut world = GameplayWorld::new();
    world.set_nav_graph(Some(
        ss2_world::nav::NavGraph::new(nav_mesh_around_a_wall()),
    ));
    let report = world.spawn_records(&[puppet_record(221, 100, 100, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().position = Vec3::new(0.0, 0.0, 1.0);
    let target = [Vec3::new(0.0, 0.0, -20.0)];
    let dt = 1.0 / 60.0;
    let mut reached = false;
    let mut max_abs_x_in_the_gap_band: f32 = 0.0;
    for _ in 0..1200 {
        world.think_ai(&physics, &target, &profile, dt);
        let pos = world.puppet(id).unwrap().position;
        if (-3.0..2.0).contains(&pos.z) {
            max_abs_x_in_the_gap_band = max_abs_x_in_the_gap_band.max(pos.x.abs());
        }
        let horizontal = Vec3::new(pos.x - target[0].x, 0.0, pos.z - target[0].z).length();
        if horizontal <= profile.attack_range + 0.5 {
            reached = true;
            break;
        }
    }
    assert!(
        reached,
        "never got close to the target: {:?}",
        world.puppet(id).unwrap().position
    );
    // It really went round the wall's own x range ([-5, 5]) while crossing its z band, rather
    // than walking straight through the gap at x = 0 as the no-nav-mesh test above does. The
    // route's waypoints are the links' centres pushed 0.01 m into the flanking node (T09-045:
    // the original's path is not smoothed), so it passes along the node's own edge at x = -5.
    assert!(
        max_abs_x_in_the_gap_band > 4.9,
        "never detoured outside the wall's own x range while crossing: {max_abs_x_in_the_gap_band}"
    );
}

// ---- T09-045: the navigation mover in `think_ai` ----------------------------------------------

/// A world with `graph` as its mesh and one puppet per entry of `positions`, each with the
/// fallback stand-in brain (a melee band of 3 m, a straight-at-the-foe default mover).
fn nav_world(
    graph: ss2_world::nav::NavGraph,
    positions: &[Vec3],
    edit: impl Fn(Record) -> Record,
) -> (GameplayWorld, Vec<EntityId>) {
    let mut world = GameplayWorld::new();
    world.set_nav_graph(Some(graph));
    let records: Vec<Record> = (0..positions.len())
        .map(|i| edit(puppet_record(4000 + i as u32, 100, 100, 0, 0)))
        .collect();
    let report = world.spawn_records(&records);
    let ids: Vec<EntityId> = report.entities.iter().map(|e| e.1.unwrap()).collect();
    for (id, &position) in ids.iter().zip(positions) {
        world.puppet_mut(*id).unwrap().position = position;
    }
    (world, ids)
}

fn horizontal(a: Vec3, b: Vec3) -> f32 {
    Vec3::new(a.x - b.x, 0.0, a.z - b.z).length()
}

/// A puppet whose line to the foe crosses a hole of the mesh asks for navigation, is on the
/// navigation mover (`MR_NAVIGATION`) while it walks the path and is back on its band's mover
/// (`MR_AREA`) for the last stretch; it arrives and never enters the hole.
#[test]
fn a_puppet_goes_round_a_hole_of_the_mesh_on_the_navigation_mover() {
    use crate::ai::MoverReason;
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let (mut world, ids) = nav_world(
        crate::navigation::tests::ring(),
        &[Vec3::new(30.0, 0.0, 5.0)],
        |r| r,
    );
    let id = ids[0];
    let foe = [Vec3::new(30.0, 0.0, 55.0)];
    let mut reasons = Vec::new();
    let mut deepest = f32::MIN;
    let mut arrived = None;
    for tick in 0..1500 {
        world.think_ai(&physics, &foe, &profile, 1.0 / 60.0);
        let puppet = world.puppet(id).unwrap();
        if reasons.last() != Some(&puppet.blackboard.mover_reason) {
            reasons.push(puppet.blackboard.mover_reason);
        }
        let p = puppet.position;
        deepest = deepest.max(
            (p.x - 20.0)
                .min(40.0 - p.x)
                .min((p.z - 20.0).min(40.0 - p.z)),
        );
        if arrived.is_none() && horizontal(p, foe[0]) <= profile.attack_range + 0.5 {
            arrived = Some(tick);
        }
    }
    assert!(arrived.is_some(), "never reached the foe");
    assert!(deepest < 0.5, "walked {deepest} m into the hole");
    assert!(reasons.contains(&MoverReason::Navigation), "{reasons:?}");
    assert_eq!(
        reasons.last(),
        Some(&MoverReason::Area),
        "back on the band's mover: {reasons:?}"
    );
    assert!(world.puppet(id).unwrap().nav.plans() >= 1);
}

/// A floor, and a walkway `height` over it that nothing leads up to.
fn floor_and_walkway(height: f32) -> ss2_world::nav::NavGraph {
    let mut mesh = crate::navigation::tests::mesh_of(&[(0, 0, 60, 60), (0, 40, 60, 6)]);
    mesh.nodes[1].plane[0] = height;
    ss2_world::nav::NavGraph::new(mesh)
}

/// T09-899: a player under a walkway 3 m over the floor is looked at 1.75 m over his feet, which is nearer to the walkway than to
/// the floor. The way to him still ends on his floor: nobody looks for one up there, or stands for want of it.
#[test]
fn a_puppet_comes_to_the_player_who_stands_under_a_walkway() {
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let (mut world, ids) = nav_world(floor_and_walkway(3.0), &[Vec3::new(30.0, 0.0, 5.0)], |r| r);
    let hull = crate::player_hull::PlayerHull::standing(Vec3::new(30.0, 0.0, 43.0));
    world.set_player_hull(0, hull);
    let seen_at = [hull.feet + Vec3::Y * crate::player_hull::PLAYER_VIEW_TARGET];
    for _ in 0..900 {
        world.think_ai(&physics, &seen_at, &profile, 1.0 / 60.0);
    }
    let puppet = world.puppet(ids[0]).unwrap();
    let left = horizontal(puppet.position, hull.feet);
    assert!(left <= profile.attack_range + 0.5, "{left} m away");
    assert_eq!(puppet.nav.failures(), 0, "his own floor is free");
}

/// T09-938: so does the way to another puppet, which is looked at in its eyes.
#[test]
fn a_puppet_comes_to_the_ally_who_stands_under_a_walkway() {
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let ally_at = Vec3::new(30.0, 0.0, 43.0);
    let places = [Vec3::new(30.0, 0.0, 5.0), ally_at];
    let (mut world, ids) = nav_world(floor_and_walkway(1.9), &places, |r| r);
    world.puppet_mut(ids[1]).unwrap().alignment = Alignment::Good;
    for _ in 0..900 {
        world.puppet_mut(ids[1]).unwrap().position = ally_at;
        world.think_ai(&physics, &[], &profile, 1.0 / 60.0);
    }
    let puppet = world.puppet(ids[0]).unwrap();
    let eye = world
        .puppet(ids[1])
        .unwrap()
        .eye_point(profile.eye_height)
        .y;
    assert!(eye > 1.9 / 2.0, "nearer to the walkway: {eye}");
    assert_eq!(puppet.nav.failures(), 0, "the ally's own floor is free");
    let left = horizontal(puppet.position, ally_at);
    assert!(left <= profile.attack_range + 0.5, "{left} m away");
}

/// `en_bDisableNavigation` keeps a puppet on its straight line: it walks into the hole.
#[test]
fn a_puppet_with_navigation_disabled_walks_straight() {
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let (mut world, ids) = nav_world(
        crate::navigation::tests::ring(),
        &[Vec3::new(30.0, 0.0, 5.0)],
        |r| {
            r.member(
                "SPuppetEntity",
                "en_bDisableNavigation",
                RecordValue::Int(1),
            )
        },
    );
    let foe = [Vec3::new(30.0, 0.0, 55.0)];
    let mut deepest = f32::MIN;
    for _ in 0..400 {
        world.think_ai(&physics, &foe, &profile, 1.0 / 60.0);
        let p = world.puppet(ids[0]).unwrap().position;
        deepest = deepest.max(
            (p.x - 20.0)
                .min(40.0 - p.x)
                .min((p.z - 20.0).min(40.0 - p.z)),
        );
    }
    assert!(deepest > 5.0, "went {deepest} m into the hole");
    assert_eq!(world.puppet(ids[0]).unwrap().nav.plans(), 0);
}

/// A foe on an island the puppet cannot reach: the puppet stands (`MR_NAVIGATION_FAILED`) and
/// tries again after one to three seconds, over and over.
#[test]
fn a_foe_on_an_unreachable_island_leaves_the_puppet_standing_and_retrying() {
    use crate::ai::MoverReason;
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let graph = ss2_world::nav::NavGraph::new(crate::navigation::tests::mesh_of(&[
        (0, 0, 20, 20),
        (100, 0, 20, 20),
    ]));
    let start = Vec3::new(10.0, 0.0, 10.0);
    let (mut world, ids) = nav_world(graph, &[start], |r| r);
    let foe = [Vec3::new(102.0, 0.0, 10.0)];
    let mut standing_failed = 0;
    for _ in 0..900 {
        world.think_ai(&physics, &foe, &profile, 1.0 / 60.0);
        let puppet = world.puppet(ids[0]).unwrap();
        assert_eq!(puppet.position, start, "it never moves");
        if puppet.blackboard.mover_reason == MoverReason::NavigationFailed {
            standing_failed += 1;
        }
    }
    let puppet = world.puppet(ids[0]).unwrap();
    assert!(puppet.nav.failures() >= 4, "{}", puppet.nav.failures());
    assert!(standing_failed > 600, "{standing_failed} ticks failed");
}

/// 200 puppets whose line to the foe is blocked all plan, but never more than the budget's
/// allowance in one tick; every one of them reaches the foe round the hole.
#[test]
fn two_hundred_puppets_plan_within_the_path_budget_and_all_arrive() {
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let positions: Vec<Vec3> = (0..200)
        .map(|i| {
            Vec3::new(
                4.0 + (i % 20) as f32 * 2.6,
                0.0,
                2.0 + (i / 20) as f32 * 1.7,
            )
        })
        .collect();
    let (mut world, ids) = nav_world(crate::navigation::tests::ring(), &positions, |r| r);
    let foe = [Vec3::new(30.0, 0.0, 55.0)];
    let allowance = crate::ai_budget::PathConfig::default().max_per_tick as u32;
    let mut before = 0_u32;
    let mut most_in_a_tick = 0;
    let mut last_tick_with_a_plan = 0;
    let started = std::time::Instant::now();
    let mut slowest = std::time::Duration::ZERO;
    for tick in 0..1800 {
        let t0 = std::time::Instant::now();
        world.think_ai(&physics, &foe, &profile, 1.0 / 60.0);
        slowest = slowest.max(t0.elapsed());
        let total: u32 = ids
            .iter()
            .map(|id| world.puppet(*id).unwrap().nav.plans())
            .sum();
        most_in_a_tick = most_in_a_tick.max(total - before);
        if total != before {
            last_tick_with_a_plan = tick;
        }
        before = total;
    }
    let planned = ids
        .iter()
        .filter(|id| world.puppet(**id).unwrap().nav.plans() >= 1)
        .count();
    let per_tick = started.elapsed() / 1800;
    println!(
        "200 puppets: {per_tick:?} per think_ai tick on average (debug build), slowest {slowest:?},          most plans in one tick {most_in_a_tick}, {planned} of 200 planned, the last plan in tick {last_tick_with_a_plan}"
    );
    assert!(
        most_in_a_tick <= allowance,
        "{most_in_a_tick} plans in one tick, the allowance is {allowance}"
    );
    // Most of the crowd stands where the line to the foe crosses the hole (the rest sees the
    // foe past its edge) and so plans; the budget spread the plans over many ticks.
    assert!(planned > 100, "only {planned} puppets planned");
    assert!(last_tick_with_a_plan > 10, "the plans were not spread");
    // T09-130: the puppets are bodies now (they keep out of each other, `crate::hull::Crowd`), so
    // 200 of them cannot all stand within the attack range of one point: the ones in front pack
    // into a disc round it (bodies 0.85 m apart: about 6.3 m across the radius) and the rest
    // queue behind them in the ring's corridor.
    let spots: Vec<Vec3> = ids
        .iter()
        .map(|id| world.puppet(*id).unwrap().position)
        .collect();
    let near = spots
        .iter()
        .filter(|p| horizontal(**p, foe[0]) <= profile.attack_range + 1.5 + 7.5)
        .count();
    assert!(near >= 150, "only {near} of 200 reached the foe's crowd");
    // The crowd is a soft, bounded-pass separation and the packed state is chaotic: the one
    // closest pair differs between platforms (0.54 m on x86-64 Windows, 0.47 m on aarch64 macOS,
    // from the platforms' own `sin`/`cos`/`hypot`), so the test asks what holds on all of them:
    // nobody stands inside another body, and squeezed pairs are rare.
    let nearest: Vec<f32> = spots
        .iter()
        .enumerate()
        .map(|(i, a)| {
            spots
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, b)| horizontal(*a, *b))
                .fold(f32::MAX, f32::min)
        })
        .collect();
    let closest = nearest.iter().copied().fold(f32::MAX, f32::min);
    let squeezed = nearest.iter().filter(|d| **d < 0.5).count();
    println!("closest two puppets {closest} m, {squeezed} of 200 closer than 0.5 m to another");
    assert!(closest > 0.3, "two puppets stand {closest} m apart");
    assert!(
        squeezed <= 8,
        "{squeezed} of 200 puppets stand closer than 0.5 m to another (closest {closest} m)"
    );
}

// ---- T09-046: tactics and patrols in `think_ai` ------------------------------------------------

/// A world with markers at `(0, 0, -20 k)` for `k` = 1..=`count` linked in a chain (entities
/// 1001...), one live puppet at the origin, and the tactic table `tactics` (entities 2001...).
fn patrol_world(
    count: u32,
    tactics: &[crate::tactics::TacticDef],
) -> (GameplayWorld, EntityId, Vec<EntityId>) {
    use crate::markers::PathMarker;
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(5000, 100, 100, 0, 0)]);
    let puppet = report.entities[0].1.unwrap();
    world.puppet_mut(puppet).unwrap().position = Vec3::ZERO;
    for k in 1..=count {
        world.insert_marker(
            EntityId::new(1000 + k, 0),
            PathMarker {
                position: Vec3::new(0.0, 0.0, -20.0 * k as f32),
                rotation: ss2_core::math::Quat::IDENTITY,
                next: (k < count).then(|| EntityId::new(1001 + k, 0)),
                back: (k > 1).then(|| EntityId::new(999 + k, 0)),
                number: 7000 + k,
            },
        );
    }
    let ids: Vec<EntityId> = (0..tactics.len() as u32)
        .map(|i| EntityId::new(2001 + i, 0))
        .collect();
    for (id, tactic) in ids.iter().zip(tactics) {
        world.insert_tactic(*id, *tactic);
    }
    (world, puppet, ids)
}

#[test]
fn a_wall_hit_goes_to_the_mover_that_walks_the_puppet() {
    let (mut world, puppet, _) = patrol_world(1, &[]);
    let puppet = world.puppet_mut(puppet).unwrap();
    puppet.blackboard.mover = crate::movers::MoverKind::CircleAroundFoe { circle_right: true };
    // A tactic walks the puppet: the band's mover, which does not, takes no notice.
    puppet.blackboard.set_tactic(1.0);
    let def = patrol_tactic(crate::tactics::OnLastMarker::StayForever);
    let circle = crate::tactics::MoverSpec {
        kind: crate::tactics::TacticMoverKind::Steer(crate::tactics::SteerSpec {
            mover: crate::movers::MoverKind::CircleAroundFoe { circle_right: true },
            ranges: Some((8.0, 16.0)),
            air: None,
            circle_flip: None,
            random_direction: false,
        }),
        speed_multiplier: 1.0,
        look_at_foe: true,
    };
    let run = crate::tactics::TacticRun::new(&def, circle, 1.0, Vec3::ZERO);
    puppet.patrol.run = Some(run.clone());
    puppet.circle_wall_hit(2.0);
    assert_eq!(
        puppet.blackboard.mover,
        crate::movers::MoverKind::CircleAroundFoe { circle_right: true }
    );
    assert_ne!(puppet.patrol.run, Some(run), "the tactic's circle turned");
    puppet.blackboard.release_mover();
    puppet.circle_wall_hit(3.0);
    assert_eq!(
        puppet.blackboard.mover,
        crate::movers::MoverKind::CircleAroundFoe {
            circle_right: false
        }
    );
}

#[test]
fn a_tactic_s_away_mover_backs_off_from_a_foe_no_band_holds() {
    use crate::tactics::{MoverSpec, SteerSpec, TacticMoverKind};
    let away = crate::tactics::TacticDef {
        mover: Some(MoverSpec {
            kind: TacticMoverKind::Steer(SteerSpec {
                mover: crate::movers::MoverKind::AwayFromFoe,
                ranges: None,
                air: None,
                circle_flip: None,
                random_direction: false,
            }),
            speed_multiplier: 1.0,
            look_at_foe: false,
        }),
        auto_off_time: -1.0,
        auto_off_distance: -1.0,
        stop_when_has_foe: false,
        next: None,
        marker: None,
    };
    let (mut world, puppet, tactics) = patrol_world(2, &[away]);
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let foe = [Vec3::new(0.0, 0.0, -60.0)];
    for _ in 0..60 {
        world.think_ai(&physics, &foe, &profile, 1.0 / 60.0);
    }
    world.action_for_test(
        MacroValue::Entity(puppet),
        "SetTacticEntity",
        &[MacroValue::Entity(tactics[0])],
    );
    for _ in 0..5 {
        world.think_ai(&physics, &foe, &profile, 1.0 / 60.0);
    }
    let p = world.puppet(puppet).unwrap();
    assert_eq!(p.blackboard.band, None, "no band holds a foe that far");
    let at = p.position;
    for _ in 0..120 {
        world.think_ai(&physics, &foe, &profile, 1.0 / 60.0);
    }
    let now = world.puppet(puppet).unwrap().position;
    assert!(now.z > at.z + 1.0, "it backs off: {at:?} -> {now:?}");
}

fn patrol_tactic(on_last: crate::tactics::OnLastMarker) -> crate::tactics::TacticDef {
    use crate::tactics::{InitialDirection, MoverSpec, OrderedParams, TacticMoverKind};
    crate::tactics::TacticDef {
        mover: Some(MoverSpec {
            kind: TacticMoverKind::Ordered(OrderedParams {
                initial: InitialDirection::Forward,
                change_period: -1.0,
                wait_min: 0.0,
                wait_max: 0.0,
                on_last,
            }),
            speed_multiplier: 1.0,
            look_at_foe: false,
        }),
        auto_off_time: -1.0,
        auto_off_distance: -1.0,
        stop_when_has_foe: false,
        next: None,
        marker: Some(EntityId::new(1001, 0)),
    }
}

fn deliver_events(world: &mut GameplayWorld) {
    for _ in 0..3 {
        world.think_triggers(1.0 / 60.0, Vec3::new(1.0e6, 1.0e6, 1.0e6));
    }
}

/// The default tactic is taken at the puppet's first call; its marker mover walks the puppet along
/// the chain without a foe, sends `TacticMarkerReached` at the ordinary markers and
/// `LastTacticMarkerReached` at the last, and the brain sends `TacticEnded` when the mover ends.
#[test]
fn a_puppet_with_a_default_patrol_tactic_walks_its_markers_and_the_script_hears_every_event() {
    let (mut world, puppet, tactics) = patrol_world(
        3,
        &[patrol_tactic(crate::tactics::OnLastMarker::StopUsingTactic)],
    );
    {
        let p = world.puppet_mut(puppet).unwrap();
        p.patrol.default_tactic = Some(tactics[0]);
        p.patrol.desired_tactic = Some(tactics[0]);
    }
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let mut reasons = Vec::new();
    for _ in 0..1500 {
        world.think_ai(&physics, &[], &profile, 1.0 / 60.0);
        deliver_events(&mut world);
        let r = world.puppet(puppet).unwrap().blackboard.mover_reason;
        if reasons.last() != Some(&r) {
            reasons.push(r);
        }
    }
    let p = world.puppet(puppet).unwrap();
    assert!(
        (p.position - Vec3::new(0.0, 0.0, -60.0)).length() < 0.5,
        "stopped on the last marker: {:?}",
        p.position
    );
    let events = world.named_event_counts();
    assert_eq!(events.get("TacticMarkerReached"), Some(&2), "{events:?}");
    assert_eq!(
        events.get("LastTacticMarkerReached"),
        Some(&1),
        "{events:?}"
    );
    assert_eq!(events.get("TacticEnded"), Some(&1), "{events:?}");
    assert_eq!(
        reasons.first(),
        Some(&crate::ai::MoverReason::Tactic),
        "the tactic's mover runs: {reasons:?}"
    );
    assert!(p.patrol.current_tactic.is_none(), "and the tactic is over");
    assert_eq!(p.patrol.markers.last_reached, Some(EntityId::new(1003, 0)));
}

/// A pending tactic replaces the band's mover even while the puppet chases a foe
/// (`brain-movement.md` 3.1).
#[test]
fn a_pending_tactic_replaces_the_band_mover_of_a_puppet_with_a_foe() {
    use crate::tactics::{MoverSpec, SteerSpec, TacticMoverKind};
    let dont_move = crate::tactics::TacticDef {
        mover: Some(MoverSpec {
            kind: TacticMoverKind::Steer(SteerSpec {
                mover: crate::movers::MoverKind::DontMove,
                ranges: None,
                air: None,
                circle_flip: None,
                random_direction: false,
            }),
            speed_multiplier: 1.0,
            look_at_foe: true,
        }),
        auto_off_time: -1.0,
        auto_off_distance: -1.0,
        stop_when_has_foe: false,
        next: None,
        marker: None,
    };
    let (mut world, puppet, tactics) = patrol_world(2, &[dont_move]);
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let foe = [Vec3::new(0.0, 0.0, -60.0)];
    for _ in 0..60 {
        world.think_ai(&physics, &foe, &profile, 1.0 / 60.0);
    }
    let walking = world.puppet(puppet).unwrap().position;
    assert!(walking.z < -4.0, "it chases the foe: {walking:?}");
    // A script gives it the tactic.
    let outcome = world.action_for_test(
        MacroValue::Entity(puppet),
        "SetTacticEntity",
        &[MacroValue::Entity(tactics[0])],
    );
    assert_eq!(outcome, crate::macros::ActionOutcome::Done);
    assert_eq!(
        world.puppet(puppet).unwrap().patrol.desired_tactic,
        Some(tactics[0]),
        "the macro only sets the desired member"
    );
    for _ in 0..5 {
        world.think_ai(&physics, &foe, &profile, 1.0 / 60.0);
    }
    let p = world.puppet(puppet).unwrap();
    assert_eq!(p.blackboard.mover_reason, crate::ai::MoverReason::Tactic);
    let at = p.position;
    for _ in 0..120 {
        world.think_ai(&physics, &foe, &profile, 1.0 / 60.0);
    }
    assert!(
        (world.puppet(puppet).unwrap().position - at).length() < 0.01,
        "the tactic's don't-move mover stands though the foe is far"
    );
}

/// A diamond mover fans out to its side of the line to the foe, then closes in.
#[test]
fn a_puppet_with_a_diamond_tactic_fans_out_to_the_side_and_converges_on_the_foe() {
    use crate::tactics::{DiamondParams, MoverSpec, TacticMoverKind};
    let diamond = crate::tactics::TacticDef {
        mover: Some(MoverSpec {
            kind: TacticMoverKind::Diamond(DiamondParams {
                allowed: 1,
                min_offset: 10.0,
                max_offset: 10.0,
                random_offset: 0.0,
                randomize_period: -1.0,
                dispersion: 20.0,
                focusing: 30.0,
            }),
            speed_multiplier: 1.25,
            look_at_foe: true,
        }),
        auto_off_time: -1.0,
        auto_off_distance: 10.0,
        stop_when_has_foe: false,
        next: None,
        marker: None,
    };
    let (mut world, puppet, tactics) = patrol_world(1, &[diamond]);
    {
        let p = world.puppet_mut(puppet).unwrap();
        p.patrol.default_tactic = Some(tactics[0]);
        p.patrol.desired_tactic = Some(tactics[0]);
    }
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let foe = [Vec3::new(0.0, 0.0, -90.0)];
    let mut widest = 0.0_f32;
    let mut nearest = f32::MAX;
    for _ in 0..1800 {
        world.think_ai(&physics, &foe, &profile, 1.0 / 60.0);
        let at = world.puppet(puppet).unwrap().position;
        widest = widest.max(at.x.abs());
        nearest = nearest.min(horizontal(at, foe[0]));
    }
    assert!(widest > 5.0, "it swung out to its side: {widest}");
    assert!(
        nearest < 12.0,
        "and closed in until the auto-off distance of 10 ended the tactic: {nearest}"
    );
    assert!(
        world
            .puppet(puppet)
            .unwrap()
            .patrol
            .current_tactic
            .is_none(),
        "the tactic ended near the foe"
    );
}

/// `PatrolMarkers` starts the brain's patrol (a latent call that ends with it); a foe stops it.
#[test]
fn a_script_patrol_is_latent_sends_marker_events_and_a_foe_stops_it() {
    let (mut world, puppet, _) = patrol_world(3, &[]);
    let marker = |k: u32| EntityId::new(1000 + k, 0);
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let outcome = world.action_for_test(
        MacroValue::Entity(puppet),
        "PatrolMarkers",
        &[MacroValue::Entity(marker(1)), MacroValue::Int(0)],
    );
    assert_eq!(
        outcome,
        crate::macros::ActionOutcome::Latent(puppet),
        "the script waits"
    );
    for _ in 0..1500 {
        world.think_ai(&physics, &[], &profile, 1.0 / 60.0);
    }
    // The macro host reads the ended calls when the scripts tick (`WorldHost::advance`).
    assert_eq!(world.take_patrol_latent_ends(), [puppet], "the call ends");
    deliver_events(&mut world);
    let events = world.named_event_counts().clone();
    assert_eq!(events.get("MarkerReached"), Some(&3), "{events:?}");
    assert_eq!(
        events.get("LastPatrolMarkerReached"),
        Some(&1),
        "{events:?}"
    );
    assert!(
        (world.puppet(puppet).unwrap().position - Vec3::new(0.0, 0.0, -60.0)).length() < 0.5,
        "{:?}",
        world.puppet(puppet).unwrap().position
    );
    // The last reached marker is a script call.
    assert_eq!(
        world.call_macro_for_test(MacroValue::Entity(puppet), "GetLastReachedMarker", &[]),
        Some(MacroValue::Entity(marker(3)))
    );

    // Started again, a foe in sight ends it before the end and wakes the script.
    let (mut world, puppet, _) = patrol_world(3, &[]);
    world.action_for_test(
        MacroValue::Entity(puppet),
        "PatrolMarkers",
        &[MacroValue::Entity(marker(1))],
    );
    for _ in 0..30 {
        world.think_ai(&physics, &[], &profile, 1.0 / 60.0);
    }
    assert!(world.puppet(puppet).unwrap().patrol.is_patrolling());
    world.wait_out_reaction_delay(&physics, &[Vec3::new(5.0, 0.0, 5.0)], &profile);
    world.think_ai(&physics, &[Vec3::new(5.0, 0.0, 5.0)], &profile, 1.0 / 60.0);
    assert!(
        !world.puppet(puppet).unwrap().patrol.is_patrolling(),
        "a foe stops the patrol"
    );
    assert_eq!(world.take_patrol_latent_ends(), [puppet]);
    // With a foe a patrol is refused and the script does not wait.
    let outcome = world.action_for_test(
        MacroValue::Entity(puppet),
        "PatrolMarkers",
        &[MacroValue::Entity(marker(1))],
    );
    assert_eq!(outcome, crate::macros::ActionOutcome::Done);
}

/// T09-855: a patroller that dies on the way wakes the script that sent it, though it leaves the
/// roster before the scripts tick.
#[test]
fn a_patrol_of_a_puppet_that_dies_wakes_its_script() {
    let (mut world, puppet, _) = patrol_world(3, &[]);
    world.action_for_test(
        MacroValue::Entity(puppet),
        "PatrolMarkers",
        &[MacroValue::Entity(EntityId::new(1001, 0))],
    );
    world.puppet_mut(puppet).unwrap().alive = false;
    world.sync_deaths();
    assert!(world.puppet(puppet).is_none());
    assert_eq!(world.take_patrol_latent_ends(), [puppet]);
    assert!(world.take_patrol_latent_ends().is_empty(), "once");
}

/// T09-855: `dm_dockingbay` orders a patrol of a puppet placed without a behaviour, no vehicle.
#[test]
fn a_puppet_without_a_behaviour_walks_the_patrol_a_script_orders() {
    let (mut world, puppet, _) = patrol_world(3, &[]);
    world.puppet_mut(puppet).unwrap().passive = true;
    let outcome = world.action_for_test(
        MacroValue::Entity(puppet),
        "PatrolMarkers",
        &[MacroValue::Entity(EntityId::new(1001, 0))],
    );
    assert_eq!(outcome, crate::macros::ActionOutcome::Latent(puppet));
    let physics = QueryWorld::new();
    for _ in 0..600 {
        world.think_rides(&physics, 1.0 / 60.0);
    }
    let at = world.puppet(puppet).unwrap().position;
    assert!(at.z < -20.0, "{at}");
}

/// A puppet with the auto-patrol flag starts walking its nearest marker chain on its first think
/// and turns on the last (`brain-movement.md` 5.4).
#[test]
fn an_auto_patrol_puppet_starts_patrolling_at_boot_on_its_closest_marker() {
    let (mut world, puppet, _) = patrol_world(3, &[]);
    world.puppet_mut(puppet).unwrap().patrol.auto_patrol = true;
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    world.think_ai(&physics, &[], &profile, 1.0 / 60.0);
    let p = world.puppet(puppet).unwrap();
    assert!(p.patrol.is_patrolling());
    assert!(p.patrol.rotate_on_last);
    for _ in 0..1500 {
        world.think_ai(&physics, &[], &profile, 1.0 / 60.0);
    }
    let p = world.puppet(puppet).unwrap();
    assert!(!p.patrol.is_patrolling(), "it finished its chain");
    assert!((p.position - Vec3::new(0.0, 0.0, -60.0)).length() < 0.5);
}

/// A script's tactic command on something that is not a puppet with a brain is counted
/// unsupported; `SetTacticEntity` with an entity that is not a tactic clears the pending one.
#[test]
fn the_script_commands_of_a_patrol_need_a_puppet_with_a_brain() {
    let (mut world, puppet, tactics) = patrol_world(
        1,
        &[patrol_tactic(crate::tactics::OnLastMarker::StayForever)],
    );
    let other = world
        .spawn_records(&[Record::new(6000, "CMacroEntity")])
        .entities[0]
        .1
        .unwrap();
    assert_eq!(
        world.action_for_test(
            MacroValue::Entity(other),
            "SetTacticEntity",
            &[MacroValue::Entity(tactics[0])]
        ),
        crate::macros::ActionOutcome::Unsupported
    );
    world.action_for_test(
        MacroValue::Entity(puppet),
        "SetTacticEntity",
        &[MacroValue::Entity(tactics[0])],
    );
    assert_eq!(
        world.puppet(puppet).unwrap().patrol.desired_tactic,
        Some(tactics[0])
    );
    world.action_for_test(
        MacroValue::Entity(puppet),
        "SetTacticEntity",
        &[MacroValue::Entity(other)],
    );
    assert_eq!(world.puppet(puppet).unwrap().patrol.desired_tactic, None);
    // The speed multiplier command.
    world.action_for_test(
        MacroValue::Entity(puppet),
        "SetPatrolingSpeedMultiplier",
        &[MacroValue::Float(0.5)],
    );
    assert_eq!(world.puppet(puppet).unwrap().patrol.patrol_speed, 0.5);
}

// ---- T09-058: knock-out triggering ------------------------------------------------------------

/// A resolved profile with a knock-out record (the chicken's own numbers,
/// `docs/re/puppet-legged-sequences.md` section 1: `kop_fKOKickImpulse` 800, `kop_fKOSleep` 1.0)
/// and a melee attack to prove it stops firing while down.
fn knockout_profile(kick_impulse: f32, sleep: f32) -> EnemyAttackProfile {
    EnemyAttackProfile {
        chase_speed: 0.0,
        melee: Some(MeleeAttack {
            range: 3.0,
            damage: 15.0,
        }),
        shoot: None,
        knockout: Some(crate::enemy_attacks::KnockOutParams {
            kick_impulse,
            sleep,
        }),
    }
}

/// A punch that pushes with `impulse` kilogram metres per second (15 for a point of damage).
pub(super) fn punch_hit(impulse: f32) -> crate::projectile::DamageHit {
    crate::projectile::DamageHit {
        impulse: None,
        amount: impulse / crate::prop_push::BLAST_IMPULSE_PER_DAMAGE,
        damage_type: DamageType::Punch,
        dealer: TargetId(0),
        direction: Vec3::new(0.0, 0.0, -1.0),
        point: Vec3::ZERO,
    }
}

/// The spec's own test vector (`docs/re/puppet-legged-sequences.md` section 1 "Knock-out gate"):
/// "a kick impulse vector of length 799 -> nothing; 801 -> `StartKO`" for `kop_fKOKickImpulse`
/// 800.
#[test]
fn an_impulse_just_below_the_threshold_does_not_knock_out_and_just_above_does() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(300, 1_000_000, 1_000_000, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().attack = Some(knockout_profile(800.0, 1.0));

    {
        let mut targets = world.damage_targets_mut();
        assert!(!targets[0].receive_damage(punch_hit(799.0)));
    }
    assert_eq!(
        world.puppet(id).unwrap().ko,
        KnockOutState::None,
        "799 is below the 800 threshold: nothing"
    );
    // The burst is over: what it pushed with is forgotten.
    world
        .puppet_mut(id)
        .unwrap()
        .death_motion
        .tick(Vec3::ZERO, 1.0);

    {
        let mut targets = world.damage_targets_mut();
        targets[0].receive_damage(punch_hit(801.0));
    }
    assert!(
        matches!(world.puppet(id).unwrap().ko, KnockOutState::Down { .. }),
        "801 is above the 800 threshold: StartKO"
    );
}

/// A puppet with no resolved [`EnemyAttackProfile::knockout`] (the common case: 72 of 82 legged
/// files have `kop_bCanBeInKO` unset, and every unresolved/fallback puppet) is never knocked out,
/// however large the impulse.
#[test]
fn a_puppet_with_no_knockout_record_is_never_knocked_out() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(301, 10_000_000, 10_000_000, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    assert!(world.puppet(id).unwrap().attack.is_none());
    {
        let mut targets = world.damage_targets_mut();
        targets[0].receive_damage(punch_hit(1_000_000.0));
    }
    assert_eq!(world.puppet(id).unwrap().ko, KnockOutState::None);
}

/// The 0.25 s restart gate (`docs/re/puppet-legged-sequences.md` section 1: "`StartKO` ... ignored
/// when less than 0.25 s have passed since the last knock-out start"): a second knock-out-worthy
/// hit landing on an already-down puppet changes nothing (the "already in KO" guard — the gate
/// itself cannot be observed independently of it with no wall clock on `receive_damage`, module
/// docs on `PuppetRuntime::try_start_knock_out`).
#[test]
fn a_second_hit_while_already_down_does_not_restart_or_extend_the_knock_out() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(302, 1_000_000, 1_000_000, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().attack = Some(knockout_profile(800.0, 2.0));
    {
        let mut targets = world.damage_targets_mut();
        targets[0].receive_damage(punch_hit(900.0));
    }
    let remaining_after_first = match world.puppet(id).unwrap().ko {
        KnockOutState::Down { remaining } => remaining,
        KnockOutState::None => panic!("the first hit should have started a knock-out"),
    };
    {
        let mut targets = world.damage_targets_mut();
        targets[0].receive_damage(punch_hit(900.0));
    }
    assert_eq!(
        world.puppet(id).unwrap().ko,
        KnockOutState::Down {
            remaining: remaining_after_first
        },
        "a second hit while already down must not restart the countdown"
    );
}

/// The duration (module docs on `KNOCK_OUT_GET_UP_SECONDS`: `kop_fKOSleep` plus the spec's own
/// "1.0 s without an animation" get-up) and getting up: the puppet stays `Down` for the whole
/// `sleep + 1.0` window and is back to `KnockOutState::None` (and able to attack again) the tick
/// after.
#[test]
fn the_knock_out_lasts_sleep_plus_the_get_up_wait_then_the_puppet_gets_up() {
    let physics = ss2_physics::query::QueryWorld::new();
    let profile = AiProfile::default();
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(303, 1_000_000, 1_000_000, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().position = Vec3::new(0.0, 0.0, 0.0);
    world.puppet_mut(id).unwrap().attack = Some(knockout_profile(800.0, 2.0)); // sleep 2.0
    {
        let mut targets = world.damage_targets_mut();
        targets[0].receive_damage(punch_hit(900.0));
    }
    assert!(matches!(
        world.puppet(id).unwrap().ko,
        KnockOutState::Down { .. }
    ));

    let dt = 1.0 / 60.0;
    let target = [Vec3::new(1.0, 0.0, 0.0)]; // well inside melee range the whole time
    let total_wait = 2.0 + crate::entities::KNOCK_OUT_GET_UP_SECONDS; // 3.0 s
    // Comfortably short of the window: must still be down (a little slack either side of exact
    // float accumulation, since `dt` does not divide `total_wait` evenly).
    let safely_before = ((total_wait - 2.0 * dt) / dt).floor() as u32;
    let mut attacks_before_up = 0;
    for _ in 0..safely_before {
        attacks_before_up += world.think_ai(&physics, &target, &profile, dt).len();
        assert!(
            matches!(world.puppet(id).unwrap().ko, KnockOutState::Down { .. }),
            "still within the {total_wait} s window"
        );
    }
    assert_eq!(attacks_before_up, 0, "no attack while still down");

    // Keep ticking until it gets up (within a couple of ticks of the exact window).
    let mut attacks_on_getting_up = 0;
    for _ in 0..4 {
        attacks_on_getting_up = world.think_ai(&physics, &target, &profile, dt).len();
        if world.puppet(id).unwrap().ko == KnockOutState::None {
            break;
        }
    }
    assert_eq!(
        world.puppet(id).unwrap().ko,
        KnockOutState::None,
        "the full sleep + get-up window has elapsed"
    );
    assert_eq!(
        attacks_on_getting_up, 1,
        "back up and in melee range: it attacks again the very tick it gets up"
    );
}

/// "No attack while knocked out" (roadmap line item 2): a knocked-out puppet standing well inside
/// its own melee range fires nothing, tick after tick, until it gets up.
#[test]
fn a_knocked_out_puppet_never_attacks_while_down() {
    let physics = ss2_physics::query::QueryWorld::new();
    let profile = AiProfile::default();
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(304, 1_000_000, 1_000_000, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().position = Vec3::new(0.0, 0.0, 0.0);
    world.puppet_mut(id).unwrap().attack = Some(knockout_profile(800.0, 1.0)); // sleep 1.0
    {
        let mut targets = world.damage_targets_mut();
        targets[0].receive_damage(punch_hit(900.0));
    }

    let dt = 1.0 / 60.0;
    let target = [Vec3::new(1.0, 0.0, 0.0)];
    let mut total_attacks = 0;
    // 1.0 s sleep + 1.0 s get-up = 2.0 s; stop just short of it.
    for _ in 0..((2.0_f32 / dt) as u32 - 1) {
        total_attacks += world.think_ai(&physics, &target, &profile, dt).len();
    }
    assert_eq!(total_attacks, 0, "no attack fired while knocked out");
    assert!(matches!(
        world.puppet(id).unwrap().ko,
        KnockOutState::Down { .. }
    ));
}

/// Determinism: an identical hit-then-chase-then-attack trace (knock-out start, the `Down`
/// countdown, the get-up tick, and every attack fired after) is identical on every run.
#[test]
fn knock_out_triggering_is_deterministic() {
    let run = || {
        let physics = ss2_physics::query::QueryWorld::new();
        let profile = AiProfile::default();
        let mut world = GameplayWorld::new();
        let report = world.spawn_records(&[puppet_record(305, 1_000_000, 1_000_000, 0, 0)]);
        let id = report.entities[0].1.unwrap();
        world.puppet_mut(id).unwrap().position = Vec3::new(0.0, 0.0, 0.0);
        world.puppet_mut(id).unwrap().attack = Some(knockout_profile(800.0, 1.0));
        {
            let mut targets = world.damage_targets_mut();
            targets[0].receive_damage(punch_hit(900.0));
        }
        let dt = 1.0 / 60.0;
        let target = [Vec3::new(1.0, 0.0, 0.0)];
        let mut trace = Vec::new();
        for _ in 0..180 {
            let attacks = world.think_ai(&physics, &target, &profile, dt);
            trace.push((world.puppet(id).unwrap().ko, attacks.len()));
        }
        trace
    };
    assert_eq!(run(), run(), "identical input must give an identical trace");
}

// ---- T09-004: hit reactions & death (animation intent, corpse cleanup) ------------------------

/// Idle with no foe in sight; [`AnimIntent::Run`] while actually chasing one (`crate::puppet_anim`
/// module docs: a puppet moves at exactly its own chase speed while chasing, well above
/// [`puppet_anim::WALK_RUN_SPEED_SPLIT`] of it, so a single chasing tick is enough to tell the two
/// apart — the walk/run split itself is `puppet_anim`'s own unit tests' job).
#[test]
fn think_ai_sets_idle_with_no_foe_and_run_while_actually_chasing() {
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(400, 100, 100, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().position = Vec3::new(0.0, 0.0, 0.0);
    world.puppet_mut(id).unwrap().attack = Some(EnemyAttackProfile {
        chase_speed: 8.0,
        melee: None,
        shoot: None,
        knockout: None,
    });

    world.think_ai(&physics, &[], &profile, 1.0 / 60.0);
    assert_eq!(world.puppet(id).unwrap().anim, AnimIntent::Idle);

    // Far outside melee/shoot range (no attack record at all), so this tick only chases.
    let target = [Vec3::new(0.0, 0.0, -50.0)];
    world.wait_out_reaction_delay(&physics, &target, &profile);
    world.think_ai(&physics, &target, &profile, 1.0 / 60.0);
    assert_eq!(world.puppet(id).unwrap().anim, AnimIntent::Run);
}

/// The tick an attack actually fires gets the matching attack intent (module docs on
/// [`puppet_anim::resolve_intent`]'s priority): melee for a melee-capable enemy in its own range,
/// shoot for a shoot-only one.
#[test]
fn think_ai_sets_the_matching_attack_intent_on_the_firing_tick() {
    let physics = QueryWorld::new();
    let profile = AiProfile::default();

    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(401, 100, 100, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().position = Vec3::new(0.0, 0.0, 0.0);
    world.puppet_mut(id).unwrap().attack = Some(melee_and_shoot_profile());
    let close = [Vec3::new(2.0, 0.0, 0.0)];
    world.wait_out_reaction_delay(&physics, &close, &profile);
    world.think_ai(&physics, &close, &profile, 1.0 / 60.0);
    assert_eq!(world.puppet(id).unwrap().anim, AnimIntent::AttackMelee);

    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(402, 100, 100, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().position = Vec3::new(0.0, 0.0, 0.0);
    world.puppet_mut(id).unwrap().attack = Some(EnemyAttackProfile {
        melee: None,
        ..melee_and_shoot_profile()
    });
    let far = [Vec3::new(15.0, 0.0, 0.0)];
    world.wait_out_reaction_delay(&physics, &far, &profile);
    world.think_ai(&physics, &far, &profile, 1.0 / 60.0);
    assert_eq!(world.puppet(id).unwrap().anim, AnimIntent::AttackShoot);
}

/// A hit has no animation of its own (T09-193): the intent stays what it was.
#[test]
fn a_non_fatal_hit_does_not_interrupt_the_animation() {
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(403, 1_000_000, 1_000_000, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().position = Vec3::new(0.0, 0.0, 0.0);
    {
        let mut targets = world.damage_targets_mut();
        targets[0].receive_damage(punch_hit(10.0));
    }
    assert!(world.puppet(id).unwrap().alive, "a weak punch is non-fatal");

    world.think_ai(&physics, &[], &profile, 1.0 / 60.0);
    assert_eq!(world.puppet(id).unwrap().anim, AnimIntent::Idle);
}

/// A fatal hit still removes the puppet from the AI/damage rosters at once (`sync_deaths`'s own
/// docs: "gameplay death stays immediate") but leaves a [`Corpse`] behind with the puppet's own
/// last placement and `.ep` path, counted down by `tick_corpses` and dropped once its
/// [`CORPSE_CLEANUP_SECONDS`] budget is spent — not before.
#[test]
fn a_fatal_hit_leaves_a_corpse_that_is_cleaned_up_after_its_own_budget() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(404, 10, 10, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().position = Vec3::new(5.0, 0.0, 7.0);
    world.puppet_mut(id).unwrap().params_path = Some("content/puppets/beheader.ep".into());
    let position = world.puppet(id).unwrap().position;
    let model_transform = world.puppet(id).unwrap().model_transform;

    {
        let mut targets = world.damage_targets_mut();
        assert!(targets[0].receive_damage(punch_hit(300.0)));
    }
    assert_eq!(world.corpses().count(), 0, "not a corpse until synced");
    world.sync_deaths();

    let corpses: Vec<&Corpse> = world.corpses().collect();
    assert_eq!(corpses.len(), 1);
    assert_eq!(corpses[0].entity, id);
    assert_eq!(corpses[0].position, position);
    assert_eq!(corpses[0].model_transform, model_transform);
    assert_eq!(
        corpses[0].params_path.as_deref(),
        Some("content/puppets/beheader.ep")
    );
    assert!((corpses[0].remaining() - CORPSE_CLEANUP_SECONDS).abs() < 1e-6);
    // T08-161: one that never goes away can be drawn, one of a host's impossible numbers cannot.
    let mut odd = corpses[0].clone();
    odd.remaining = f32::INFINITY;
    assert!(corpses[0].is_drawable() && odd.is_drawable());
    odd.sink_seconds = f32::INFINITY;
    assert!(!odd.is_drawable());

    // Non-finite/non-positive `dt` is a no-op (module docs).
    assert_eq!(world.tick_corpses(f32::NAN), 0);
    assert_eq!(world.tick_corpses(0.0), 0);
    assert_eq!(world.corpses().count(), 1);

    // Short of the budget: still drawn.
    assert_eq!(world.tick_corpses(CORPSE_CLEANUP_SECONDS - 0.01), 0);
    assert_eq!(world.corpses().count(), 1);

    // Past it: dropped.
    assert_eq!(world.tick_corpses(0.02), 1);
    assert_eq!(world.corpses().count(), 0);
}

/// T09-066: a killed puppet whose fall has a `Ragdoll` event lies down as a stiff body, and its model with it.
#[test]
fn a_corpse_goes_limp_and_its_model_lies_with_it() {
    use crate::limp_body::{LimpBody, LimpFall};
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(404, 10, 10, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    let puppet = world.puppet_mut(id).unwrap();
    puppet.position = Vec3::ZERO;
    puppet.model_transform = Mat4::IDENTITY;
    puppet.legged = true;
    puppet.params_path = Some("a.ep".into());
    // The clip keeps the model's bone upright and tilted a little; the body has to fall over by itself.
    let shape = (Vec3::new(0.3, 1.0, 0.2), Vec3::Y);
    let tilt = (Vec3::ZERO, Quat::from_rotation_x(-0.4));
    let limp = LimpBody::of_falls(vec![LimpFall::held("Fall", 0.8, shape, tilt)]);
    world.anims.puppet_clips.insert(
        "a.ep".into(),
        (
            Arc::new(crate::model_clips::ModelClips::default().with_limp_body(limp)),
            0.2,
        ),
    );
    world.damage_targets_mut()[0].receive_damage(punch_hit(300.0));
    world.sync_deaths();
    world.corpses[0].clip = Some("Fall".into());
    let physics = corpse_fall::tests::floor();
    for _ in 0..240 {
        world.step_corpses(&physics, 1.0 / 60.0);
    }
    let corpse = world.corpses().next().unwrap();
    let up = corpse.model_transform.transform_vector3(Vec3::Y);
    // Upright in the clip, so the model is turned back by the tilt from the lying body.
    let lying = corpse.model_transform * Mat4::from_quat(tilt.1);
    assert!(
        lying.transform_vector3(Vec3::Y).y.abs() < 0.1,
        "it lies: {up}"
    );
    assert!(corpse.position.y.abs() < 0.05, "at {}", corpse.position);
}

/// Determinism: an identical trace of hit/chase/attack ticks gives an identical [`AnimIntent`]
/// history and an identical corpse-cleanup outcome on every run.
#[test]
fn hit_reaction_and_death_animation_intent_is_deterministic() {
    let run = || {
        let physics = QueryWorld::new();
        let profile = AiProfile::default();
        let mut world = GameplayWorld::new();
        let report = world.spawn_records(&[puppet_record(405, 40, 40, 0, 0)]);
        let id = report.entities[0].1.unwrap();
        world.puppet_mut(id).unwrap().position = Vec3::new(0.0, 0.0, -10.0);
        world.puppet_mut(id).unwrap().attack = Some(EnemyAttackProfile {
            chase_speed: 8.0,
            ..melee_and_shoot_profile()
        });
        let target = [Vec3::new(0.0, 0.0, 0.0)];
        let dt = 1.0 / 60.0;
        let mut trace = Vec::new();
        for tick in 0..60 {
            if tick == 20 {
                let mut targets = world.damage_targets_mut();
                targets[0].receive_damage(punch_hit(5.0));
            }
            world.think_ai(&physics, &target, &profile, dt);
            trace.push(world.puppet(id).map(|p| p.anim));
        }
        world.sync_deaths();
        let cleaned = world.tick_corpses(CORPSE_CLEANUP_SECONDS + 0.1);
        (trace, cleaned, world.corpses().count())
    };
    assert_eq!(run(), run(), "identical input must give an identical trace");
}

// ---- T09-021: data-gated counts over real levels ------------------------------------------
//
// Kept as T09-021 shipped it (T09-070's campaign-wide command count is further below): written
// before any reader of a `CMacroProgram`'s own statement tree existed, so this does **not** count macro commands by kind — only how many
// `CMacroEntity` records each level places and which function each runs, both read straight off
// the record `ss2_sim::wld_records::world_records` already produces (a macro entity is a plain
// placed entity of the world, `wld-macro.md`'s own "1,094 in 50 worlds"; its *program*, by
// contrast, is a `rf_crsShared` resource, not a placed entity, which is why this is cheap and a
// full tree walk is not). Trigger areas are the real count: every one
// `GameplayWorld::spawn_level` recognises and roosters (T09-021 above).

#[test]
fn trigger_area_and_macro_entity_counts_over_a_few_real_levels() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    assert!(!levels.is_empty(), "the retail install has levels");

    let mut total_triggers = 0usize;
    let mut total_with_target = 0usize;
    let mut total_custom = 0usize;
    let mut total_macro_entities = 0usize;
    let mut macro_function_names: std::collections::BTreeMap<String, usize> =
        std::collections::BTreeMap::new();
    let mut levels_checked = 0usize;

    for level in levels.iter().take(8) {
        let Ok(wld_bytes) = vfs.read(&level.wld) else {
            continue;
        };
        levels_checked += 1;

        let mut world = GameplayWorld::new();
        if world.spawn_level(&wld_bytes).is_ok() {
            total_triggers += world.trigger_area_count();
            total_with_target += world
                .trigger_areas()
                .filter(|(_, a)| a.target.is_some())
                .count();
            total_custom += world.trigger_areas().filter(|(_, a)| a.custom).count();
        }

        if let Ok(records) = ss2_sim::wld_records::world_records(&wld_bytes) {
            for record in &records {
                if record.class != "CMacroEntity" {
                    continue;
                }
                total_macro_entities += 1;
                let function = match record.find(&ss2_sim::MemberKey::named("CMacroEntity", "11")) {
                    Some(RecordValue::Text(name)) if !name.is_empty() => name.clone(),
                    _ => "<unnamed>".to_string(),
                };
                *macro_function_names.entry(function).or_insert(0) += 1;
            }
        }
    }

    eprintln!(
        "T09-021 data-gated count over {levels_checked} levels: trigger areas={total_triggers} \
         (with target={total_with_target}, custom={total_custom}); macro entities=\
         {total_macro_entities}, distinct function names={}; the macro interpreter itself (and so \
         any per-command-kind count) is T09-070's test below",
        macro_function_names.len()
    );
    assert!(levels_checked > 0, "at least one level's bytes were read");
}

// ---- T09-070: macro scripts driven by trigger areas ------------------------------------------

/// `wld-macro.md`'s own test vector program (`PlatformControl.mac`) wired end to end: the player
/// entering a detector raises its `Activated` event, the script's `every` handler runs and its
/// `Recharge` re-arms the detector, so the next entry fires again without anyone recharging it by
/// hand. A script's own `Send event` comes back through the router to another script's handler
/// within the same tick.
#[test]
fn a_detector_drives_a_macro_handler_end_to_end() {
    use std::sync::Arc;

    use ss2_sim::wld_macro::{
        BoolExpr, EventKind, MacroBlock, MacroFunction, MacroHandler, MacroProgram, MacroStatement,
        ObjExpr,
    };

    use crate::macros::MacroValue;

    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[
        detector_record(1, [0.0, 0.0, 0.0], None, false, false, 2.0),
        Record::new(2, "CMacroEntity"),
        Record::new(3, "CMacroEntity"),
    ]);
    let detector = report.entities[0].1.unwrap();
    let (script, listener) = (report.entities[1].1.unwrap(), report.entities[2].1.unwrap());
    let block = |statements| MacroBlock { id: 0, statements };
    let on = |object: &str, event: &str| BoolExpr::Event {
        kind: EventKind::Single,
        events: vec![(ObjExpr::Var(object.into()), event.into())],
    };
    let platform = Arc::new(MacroProgram {
        functions: vec![MacroFunction {
            name: "Main".into(),
            class: String::new(),
            body: block(vec![MacroStatement::Wait(BoolExpr::False)]),
            handlers: vec![MacroHandler {
                id: 65,
                condition: BoolExpr::Every(Box::new(on("PlatformDetector", "Activated"))),
                body: block(vec![
                    MacroStatement::Action {
                        object: ObjExpr::Var("PlatformDetector".into()),
                        name: "Recharge".into(),
                        args: vec![],
                        is_async: false,
                    },
                    MacroStatement::SendEvent {
                        object: ObjExpr::This,
                        event: "Moved".into(),
                    },
                ]),
            }],
        }],
    });
    let listener_program = Arc::new(MacroProgram {
        functions: vec![MacroFunction {
            name: "Main".into(),
            class: String::new(),
            // As the retail scripts do: the handler lasts as long as the function (T09-020b).
            body: block(vec![MacroStatement::Wait(BoolExpr::False)]),
            handlers: vec![MacroHandler {
                id: 1,
                condition: BoolExpr::Every(Box::new(on("Platform", "Moved"))),
                body: block(vec![MacroStatement::Action {
                    object: ObjExpr::This,
                    name: "SayNetricsa".into(),
                    args: vec![],
                    is_async: true,
                }]),
            }],
        }],
    });
    world.add_macro_instance(
        script,
        platform,
        "Main",
        [("PlatformDetector".to_string(), MacroValue::Entity(detector))].into(),
    );
    world.add_macro_instance(
        listener,
        listener_program,
        "Main",
        [("Platform".to_string(), MacroValue::Entity(script))].into(),
    );

    assert_eq!(world.think_triggers(0.016, Vec3::new(50.0, 0.0, 0.0)), 0);
    assert!(world.macros().booted());
    for _ in 0..3 {
        // Each entry fires: the script recharged the detector after the previous one.
        assert_eq!(world.think_triggers(0.016, Vec3::ZERO), 1);
        assert_eq!(world.think_triggers(0.016, Vec3::new(50.0, 0.0, 0.0)), 0);
    }
    assert_eq!(world.named_event_counts().get("Activated"), Some(&3));
    assert_eq!(world.named_event_counts().get("Moved"), Some(&3));
    assert_eq!(
        world.macros().unsupported().get("Action SayNetricsa"),
        Some(&3),
        "the listener's handler ran each time, its unknown action counted"
    );
}

// ---- T09-072: the macro spawn commands --------------------------------------------------------

/// A one-function, no-handler program whose `Main` body is exactly `statements` — the common
/// shape every test below needs, `This` bound to whichever entity the instance is added for.
/// T09-020a: the event of a script's own `SpawnOne` is raised while the scripts run, and still
/// reaches its handler.
#[test]
fn an_event_a_script_raises_itself_reaches_its_handler() {
    use ss2_sim::wld_macro::{
        BoolExpr, EventKind, MacroBlock, MacroFunction, MacroHandler, MacroProgram, MacroStatement,
        ObjExpr,
    };

    use crate::macros::MacroValue;

    let mut world = GameplayWorld::new();
    let spec = SpawnerSpec {
        ct_total: 1,
        ct_group: 1,
        delay_initial: 100.0,
        delay_single: 100.0,
        delay_group: 100.0,
        delay_death: 100.0,
        limit_type: 3,
    };
    let report = world.spawn_records(&[
        spawner_record(100, [0.0, 0.0, 0.0], 200, spec),
        puppet_record(200, 50, 50, 0, 0),
        Record::new(300, "CMacroEntity"),
    ]);
    let spawner_id = report.entities[0].1.unwrap();
    let script_id = report.entities[2].1.unwrap();
    let spawner = || ObjExpr::Var("Spawner".into());
    let block = |statements| MacroBlock { id: 0, statements };
    let program = std::sync::Arc::new(MacroProgram {
        functions: vec![MacroFunction {
            name: "Main".into(),
            class: String::new(),
            body: block(vec![MacroStatement::Action {
                object: spawner(),
                name: "SpawnOne".into(),
                args: vec![],
                is_async: true,
            }]),
            handlers: vec![MacroHandler {
                id: 1,
                condition: BoolExpr::Event {
                    kind: EventKind::Single,
                    events: vec![(spawner(), "SpawneeAvailable".into())],
                },
                body: block(vec![MacroStatement::Assign {
                    var: "Seen".into(),
                    value: ObjExpr::Int(1),
                }]),
            }],
        }],
    });
    world.add_macro_instance(
        script_id,
        program,
        "Main",
        [("Spawner".to_string(), MacroValue::Entity(spawner_id))].into(),
    );
    for _ in 0..3 {
        world.think_triggers(0.016, Vec3::new(1.0e6, 1.0e6, 1.0e6));
    }
    assert_eq!(
        world.macros().variable(0, "Seen"),
        Some(&MacroValue::Int(1))
    );
}

/// T09-020a: the arena kills every evil character; its registered boss is not one it kills.
#[test]
fn a_registered_boss_shrugs_off_an_instant_kill() {
    use crate::projectile::{DamageHit, DamageTarget as _, DamageType};

    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(1, 100, 100, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    let hit = |amount| DamageHit {
        impulse: None,
        amount,
        damage_type: DamageType::Unset,
        dealer: crate::play::PLAYER_TARGET,
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    };
    let boss = world.puppet_mut(id).unwrap();
    boss.script.boss = true;
    assert!(!boss.receive_damage(hit(super::queries::INSTAKILL_DAMAGE)));
    assert_eq!(boss.health, 100.0);
    assert!(boss.receive_damage(hit(100.0)), "ordinary damage kills it");
}

/// T10-056: the boss bar flashes while the registered boss is invulnerable.
#[test]
fn the_bars_boss_says_whether_it_is_invulnerable() {
    use crate::macros::MacroValue;

    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(1, 100, 100, 0, 0)]);
    let boss = MacroValue::Entity(report.entities[0].1.unwrap());
    world.action_for_test(boss.clone(), "BeInvulnerable", &[]);
    assert!(!world.boss_invulnerable(), "no boss is registered");
    world.action_for_test(boss.clone(), "RegisterBoss", std::slice::from_ref(&boss));
    assert!(world.boss_invulnerable());
    world.action_for_test(boss, "BeInvulnerable", &[MacroValue::Int(0)]);
    assert!(!world.boss_invulnerable());
}

fn macro_main(
    statements: Vec<ss2_sim::wld_macro::MacroStatement>,
) -> std::sync::Arc<ss2_sim::wld_macro::MacroProgram> {
    use ss2_sim::wld_macro::{MacroBlock, MacroFunction, MacroProgram};
    std::sync::Arc::new(MacroProgram {
        functions: vec![MacroFunction {
            name: "Main".into(),
            class: String::new(),
            body: MacroBlock { id: 0, statements },
            handlers: vec![],
        }],
    })
}

#[test]
fn a_script_starts_a_spawner_with_spawn_group_and_waits_for_the_group_to_die() {
    use ss2_sim::wld_macro::{
        BoolExpr, EventKind, MacroFunction, MacroHandler, MacroStatement, ObjExpr,
    };

    use crate::macros::MacroValue;

    let mut world = GameplayWorld::new();
    let spawner = spawner_record(
        100,
        [0.0, 0.0, 0.0],
        200,
        SpawnerSpec {
            ct_total: 2,
            ct_group: 2,
            delay_initial: 0.0,
            delay_single: 0.0,
            delay_group: 0.0,
            delay_death: 0.0,
            limit_type: 3,
        },
    );
    let template = puppet_record(200, 100, 100, 0, 0);
    let script = Record::new(300, "CMacroEntity");
    let report = world.spawn_records(&[spawner, template, script]);
    let spawner_id = report.entities[0].1.unwrap();
    let script_id = report.entities[2].1.unwrap();

    let on = |event: &str| BoolExpr::Event {
        kind: EventKind::Single,
        events: vec![(ObjExpr::Var("Spawner".into()), event.into())],
    };
    let block = |statements| ss2_sim::wld_macro::MacroBlock { id: 0, statements };
    let program = std::sync::Arc::new(ss2_sim::wld_macro::MacroProgram {
        functions: vec![MacroFunction {
            name: "Main".into(),
            class: String::new(),
            body: block(vec![
                MacroStatement::Action {
                    object: ObjExpr::Var("Spawner".into()),
                    name: "SpawnGroup".into(),
                    args: vec![],
                    is_async: false,
                },
                MacroStatement::Wait(BoolExpr::False),
            ]),
            handlers: vec![
                MacroHandler {
                    id: 1,
                    condition: BoolExpr::Every(Box::new(on("GroupKilled"))),
                    body: block(vec![MacroStatement::Assign {
                        var: "GroupDone".into(),
                        value: ObjExpr::Int(1),
                    }]),
                },
                MacroHandler {
                    id: 2,
                    condition: BoolExpr::Every(Box::new(on("AllKilled"))),
                    body: block(vec![MacroStatement::Assign {
                        var: "AllDone".into(),
                        value: ObjExpr::Int(1),
                    }]),
                },
            ],
        }],
    });
    world.add_macro_instance(
        script_id,
        program,
        "Main",
        [("Spawner".to_string(), MacroValue::Entity(spawner_id))].into(),
    );

    // The chapter boot runs `Main`, which calls `SpawnGroup` on the spawner — starting it, but
    // not yet spawning anything (that is `think_spawners`' own job).
    world.think_triggers(0.016, Vec3::new(1.0e6, 1.0e6, 1.0e6));
    assert!(world.macros().booted());
    assert_eq!(world.running_spawner_count(), 1);

    // Each spawn costs three hops of `HOP_SECONDS` (module docs on `spawners`).
    let spawned = world.think_spawners(0.2);
    assert_eq!(
        spawned.len(),
        2,
        "group 2, total 2: both members made, three hops apart"
    );
    assert_eq!(
        world.running_spawner_count(),
        0,
        "done: the total is reached"
    );
    assert_eq!(
        world.macros().variable(0, "GroupDone"),
        None,
        "neither has died yet"
    );
    assert_eq!(world.macros().variable(0, "AllDone"), None);

    world.credit_spawnee_death(spawned[0]);
    assert_eq!(
        world.macros().variable(0, "GroupDone"),
        None,
        "still waits: only one of the two has died"
    );
    assert_eq!(world.macros().variable(0, "AllDone"), None);

    world.credit_spawnee_death(spawned[1]);
    assert_eq!(
        world.macros().variable(0, "GroupDone"),
        Some(&MacroValue::Int(1)),
        "the last death completes the group"
    );
    assert_eq!(
        world.macros().variable(0, "AllDone"),
        Some(&MacroValue::Int(1)),
        "and the spawner's own total"
    );
}

#[test]
fn spawn_one_and_get_last_spawned_are_routed_as_calls() {
    use ss2_sim::wld_macro::ObjExpr;

    use crate::macros::MacroValue;

    let mut world = GameplayWorld::new();
    let spawner = spawner_record(
        100,
        [1.0, 2.0, 3.0],
        200,
        SpawnerSpec {
            ct_total: 4,
            ct_group: 2,
            delay_initial: 100.0,
            delay_single: 100.0,
            delay_group: 100.0,
            delay_death: 100.0,
            limit_type: 3,
        },
    );
    let template = puppet_record(200, 50, 50, 0, 0);
    let script = Record::new(300, "CMacroEntity");
    let report = world.spawn_records(&[spawner, template, script]);
    let spawner_id = report.entities[0].1.unwrap();
    let script_id = report.entities[2].1.unwrap();

    let call = |name: &str| ObjExpr::Call {
        object: Some(Box::new(ObjExpr::Var("Spawner".into()))),
        name: name.to_string(),
        args: vec![],
    };
    let program = macro_main(vec![
        ss2_sim::wld_macro::MacroStatement::Assign {
            var: "Made".into(),
            value: call("SpawnOne"),
        },
        ss2_sim::wld_macro::MacroStatement::Assign {
            var: "Last".into(),
            value: call("GetLastSpawned"),
        },
    ]);
    world.add_macro_instance(
        script_id,
        program,
        "Main",
        [("Spawner".to_string(), MacroValue::Entity(spawner_id))].into(),
    );

    world.think_triggers(0.016, Vec3::new(1.0e6, 1.0e6, 1.0e6));
    assert!(world.macros().booted());
    assert_eq!(
        world.running_spawner_count(),
        0,
        "SpawnOne never starts a ticked procedure"
    );

    let made = world.macros().variable(0, "Made").cloned();
    let Some(MacroValue::Entity(id)) = made else {
        panic!("SpawnOne should have returned the entity it made: {made:?}");
    };
    assert_eq!(world.puppet(id).unwrap().position, Vec3::new(1.0, 2.0, 3.0));
    assert_eq!(
        world.macros().variable(0, "Last"),
        Some(&MacroValue::Entity(id)),
        "GetLastSpawned agrees with SpawnOne's own return value"
    );
    assert_eq!(
        world.macros().unsupported().get("Call SpawnOne"),
        None,
        "routed, not counted as unsupported"
    );
    assert_eq!(
        world.macros().unsupported().get("Call GetLastSpawned"),
        None
    );
}

#[test]
fn macro_triggered_spawning_is_deterministic() {
    use ss2_sim::wld_macro::{MacroStatement, ObjExpr};

    use crate::macros::MacroValue;

    let run = || {
        let mut world = GameplayWorld::new();
        let spawner = spawner_record(
            100,
            [0.0, 0.0, 0.0],
            200,
            SpawnerSpec {
                ct_total: 5,
                ct_group: 2,
                delay_initial: 0.0,
                delay_single: 0.1,
                delay_group: 0.3,
                delay_death: 0.0,
                limit_type: 3,
            },
        );
        let template = puppet_record(200, 80, 80, 0, 0);
        let script = Record::new(300, "CMacroEntity");
        let report = world.spawn_records(&[spawner, template, script]);
        let spawner_id = report.entities[0].1.unwrap();
        let script_id = report.entities[2].1.unwrap();
        let program = macro_main(vec![MacroStatement::Action {
            object: ObjExpr::Var("Spawner".into()),
            name: "SpawnSimple".into(),
            args: vec![],
            is_async: false,
        }]);
        world.add_macro_instance(
            script_id,
            program,
            "Main",
            [("Spawner".to_string(), MacroValue::Entity(spawner_id))].into(),
        );
        let mut spawned = Vec::new();
        for _ in 0..50 {
            world.think_triggers(0.1, Vec3::new(1.0e6, 1.0e6, 1.0e6));
            spawned.extend(world.think_spawners(0.1));
            if world.running_spawner_count() == 0 {
                break;
            }
        }
        (spawned, world.named_event_counts().clone())
    };
    let a = run();
    let b = run();
    assert_eq!(a.0.len(), 5, "the whole total, two fresh runs the same");
    assert_eq!(
        a, b,
        "two fresh runs with the same script spawn identically"
    );
}

// ---- T09-071: the player as a script-visible entity -------------------------------------------

#[test]
fn player_entity_ids_are_reserved_and_distinct_from_any_spawned_entity() {
    let ids: Vec<EntityId> = (0..MAX_PLAYER_SLOTS).map(player_entity_id).collect();
    for (slot, &id) in ids.iter().enumerate() {
        assert_eq!(player_slot_of(id), Some(slot as u32));
        assert_ne!(id, EntityId::NULL);
    }
    // Distinct, and nowhere near a fresh world's own first few spawned ids (0v0, 1v0, ...).
    assert_eq!(
        ids.iter().collect::<std::collections::BTreeSet<_>>().len(),
        ids.len()
    );
    for id in &ids {
        assert!(player_slot_of(EntityId::new(id.index(), 1)).is_none());
    }
    let mut world = GameplayWorld::new();
    let spawned = world.spawn_records(&[puppet_record(1, 100, 100, 0, 0)]);
    let puppet_id = spawned.entities[0].1.unwrap();
    assert!(!ids.contains(&puppet_id));
}

#[test]
fn sync_player_keeps_position_alive_and_health_fresh_and_is_queryable() {
    let mut world = GameplayWorld::new();
    assert!(world.players().next().is_none(), "nothing synced yet");
    let id = world.sync_player(0, Vec3::new(1.0, 2.0, 3.0), true, 80.0);
    assert_eq!(id, player_entity_id(0));
    assert!(world.is_player(id));
    let rec = world.player(id).unwrap();
    assert_eq!(rec.position, Vec3::new(1.0, 2.0, 3.0));
    assert!(rec.alive);
    assert_eq!(rec.health, 80.0);
    assert_eq!(world.entity_position(id), Some(Vec3::new(1.0, 2.0, 3.0)));
    // A later tick overwrites, it does not accumulate a second player.
    world.sync_player(0, Vec3::new(9.0, 0.0, 0.0), false, 0.0);
    assert_eq!(world.players().count(), 1);
    let rec = world.player(id).unwrap();
    assert_eq!(rec.position, Vec3::new(9.0, 0.0, 0.0));
    assert!(!rec.alive);
}

#[test]
fn closest_player_and_players_in_range_match_hand_built_cases() {
    let mut world = GameplayWorld::new();
    let p0 = world.sync_player(0, Vec3::new(10.0, 0.0, 0.0), true, 100.0);
    let p1 = world.sync_player(1, Vec3::new(0.0, 0.0, 5.0), true, 100.0);
    // Unlimited range (a non-finite/negative max_distance, the "omitted argument" default):
    // p1 (distance 5) is closer than p0 (distance 10) to the origin.
    assert_eq!(world.closest_player(Vec3::ZERO, f32::MAX), Some(p1));
    assert_eq!(world.closest_player(Vec3::ZERO, -1.0), Some(p1));
    // A range that excludes the closer one falls back to the next.
    assert_eq!(world.closest_player(Vec3::ZERO, 10.0), Some(p1));
    // A range that excludes both finds nobody.
    assert_eq!(world.closest_player(Vec3::ZERO, 4.0), None);
    // Exactly on the boundary is inclusive.
    assert_eq!(world.closest_player(Vec3::ZERO, 5.0), Some(p1));

    // Ascending entity id: slot 1's id (`u32::MAX - 2`) is numerically below slot 0's
    // (`u32::MAX - 1`, `player_entity_id` module docs), so `p1` sorts before `p0`.
    assert_eq!(
        world.players_in_range(Vec3::ZERO, f32::MAX),
        vec![p1, p0],
        "both, ascending entity id"
    );
    assert_eq!(world.players_in_range(Vec3::ZERO, 6.0), vec![p1]);
    assert_eq!(
        world.players_in_range(Vec3::ZERO, 4.0),
        Vec::<EntityId>::new()
    );

    // No tracked player at all: every query answers "none", not a panic or a guess.
    let empty = GameplayWorld::new();
    assert_eq!(empty.closest_player(Vec3::ZERO, f32::MAX), None);
    assert_eq!(empty.players_in_range(Vec3::ZERO, f32::MAX), Vec::new());
}

#[test]
fn characters_filters_by_class_alignment_and_range_across_players_and_puppets() {
    let mut world = GameplayWorld::new();
    let player = world.sync_player(0, Vec3::new(0.0, 0.0, 0.0), true, 100.0);
    // `puppet_record` places at [1,2,3] with alignment 1 (Evil); a second, Good, puppet far away.
    let evil_puppet = puppet_record(1, 100, 100, 0, 0);
    let mut good_puppet = Record {
        placement: Some(Transform::from_translation([50.0, 0.0, 0.0])),
        ..puppet_record(2, 100, 100, 0, 0)
    };
    // `puppet_record`'s own alignment member (`MemberKey::Named`'s own "first member called
    // `name`" rule) must be removed, not merely shadowed by a second one, or the first (Evil)
    // still wins.
    good_puppet
        .members
        .retain(|m| !(m.owner == "SPuppetEntity" && m.name == "en_baAlignment"));
    let good_puppet = good_puppet.member("SPuppetEntity", "en_baAlignment", RecordValue::Int(0));
    let report = world.spawn_records(&[evil_puppet, good_puppet]);
    let evil_id = report.entities[0].1.unwrap();
    let good_id = report.entities[1].1.unwrap();

    // No filter at all: the player and both puppets.
    let mut all = world.characters("", None, None);
    all.sort();
    let mut expected = vec![player, evil_id, good_id];
    expected.sort();
    assert_eq!(all, expected);

    // Class name: only a player matches the player class names; a puppet matches by its own
    // real (registered) class, which `SLeggedCharacterEntity` is.
    assert_eq!(
        world.characters("CPlayerPuppetEntity", None, None),
        vec![player]
    );
    let mut legged = world.characters("SLeggedCharacterEntity", None, None);
    legged.sort();
    let mut expected_legged = vec![evil_id, good_id];
    expected_legged.sort();
    assert_eq!(legged, expected_legged);
    assert_eq!(
        world.characters("NoSuchClass", None, None),
        Vec::<EntityId>::new()
    );

    // Alignment: a player is always Good; the two puppets split Evil/Good.
    let mut good_only = world.characters("", Some(Alignment::Good), None);
    good_only.sort();
    let mut expected_good = vec![player, good_id];
    expected_good.sort();
    assert_eq!(good_only, expected_good);
    assert_eq!(
        world.characters("", Some(Alignment::Evil), None),
        vec![evil_id]
    );

    // Range: only the player and the nearby (Evil) puppet are within 10 units of the origin.
    let mut near = world.characters("", None, Some((Vec3::ZERO, 10.0)));
    near.sort();
    let mut expected_near = vec![player, evil_id];
    expected_near.sort();
    assert_eq!(near, expected_near);
}

#[test]
fn entity_position_resolves_players_puppets_detectors_and_falls_back_to_none() {
    let mut world = GameplayWorld::new();
    let player = world.sync_player(0, Vec3::new(1.0, 0.0, 0.0), true, 100.0);
    let report = world.spawn_records(&[
        puppet_record(1, 100, 100, 0, 0),
        detector_record(2, [7.0, 0.0, 0.0], None, false, false, 2.0),
    ]);
    let puppet = report.entities[0].1.unwrap();
    let detector = report.entities[1].1.unwrap();
    assert_eq!(
        world.entity_position(player),
        Some(Vec3::new(1.0, 0.0, 0.0))
    );
    assert_eq!(
        world.entity_position(puppet),
        Some(Vec3::new(1.0, 2.0, 3.0))
    );
    assert_eq!(
        world.entity_position(detector),
        Some(Vec3::new(7.0, 0.0, 0.0))
    );
    assert_eq!(world.entity_position(EntityId::NULL), None);
}

#[test]
fn is_inside_answers_a_pure_spatial_test_against_a_trigger_area_without_touching_it() {
    use crate::macros::MacroValue;

    let mut world = GameplayWorld::new();
    world.spawn_records(&[detector_record(1, [0.0, 0.0, 0.0], None, false, false, 5.0)]);
    let (detector_id, _) = world.trigger_areas().next().unwrap();
    let inside = world.sync_player(0, Vec3::new(2.0, 0.0, 0.0), true, 100.0);
    let outside = world.sync_player(1, Vec3::new(50.0, 0.0, 0.0), true, 100.0);

    assert_eq!(
        world.call_macro_for_test(
            MacroValue::Entity(detector_id),
            "IsInside",
            &[MacroValue::Entity(inside)]
        ),
        Some(MacroValue::Bool(true))
    );
    assert_eq!(
        world.call_macro_for_test(
            MacroValue::Entity(detector_id),
            "IsInside",
            &[MacroValue::Entity(outside)]
        ),
        Some(MacroValue::Bool(false))
    );
    // A pure read: it never touches the area (`last_activator`/`activated` are untouched).
    let (_, area) = world.trigger_areas().next().unwrap();
    assert_eq!(area.last_activator, None);
    assert!(!area.activated);
}

#[test]
fn get_last_activator_returns_the_player_when_the_player_triggered() {
    let mut world = GameplayWorld::new();
    world.spawn_records(&[detector_record(1, [0.0, 0.0, 0.0], None, false, false, 2.0)]);
    let (detector_id, _) = world.trigger_areas().next().unwrap();
    assert_eq!(world.think_triggers(0.016, Vec3::ZERO), 1);
    assert_eq!(
        world.call_macro_for_test(MacroValue::Entity(detector_id), "GetLastActivator", &[]),
        Some(MacroValue::Entity(player_entity_id(0)))
    );
}

#[test]
fn a_script_waits_until_the_player_is_inside_an_area_then_acts() {
    use ss2_sim::wld_macro::{BoolExpr, MacroFunction, MacroStatement, MacroVariant, ObjExpr};

    use crate::macros::MacroValue;

    let mut world = GameplayWorld::new();
    world.spawn_records(&[detector_record(
        1,
        [20.0, 0.0, 0.0],
        None,
        false,
        false,
        3.0,
    )]);
    let script = Record::new(2, "CMacroEntity");
    let report = world.spawn_records(&[script]);
    let script_id = report.entities[0].1.unwrap();
    let (detector_id, _) = world.trigger_areas().next().unwrap();

    // `Wait (IsInside(Detector, ThePlayer))`, then `Assign Done = 1` — the detector itself
    // stands in for the area the roadmap line asks for ("waits until the player is inside an
    // area"), via this task's own `IsInside` reading (module docs on `GameplayWorld::
    // entity_position`: the real `CLocatorEntity` is not modelled).
    let program = std::sync::Arc::new(ss2_sim::wld_macro::MacroProgram {
        functions: vec![MacroFunction {
            name: "Main".into(),
            class: String::new(),
            body: ss2_sim::wld_macro::MacroBlock {
                id: 0,
                statements: vec![
                    MacroStatement::Wait(BoolExpr::Object(ObjExpr::Call {
                        object: Some(Box::new(ObjExpr::Var("Detector".into()))),
                        name: "IsInside".into(),
                        args: vec![MacroVariant::Var("ThePlayer".into())],
                    })),
                    MacroStatement::Assign {
                        var: "Done".into(),
                        value: ObjExpr::Int(1),
                    },
                ],
            },
            handlers: vec![],
        }],
    });
    world.add_macro_instance(
        script_id,
        program,
        "Main",
        [
            ("Detector".to_string(), MacroValue::Entity(detector_id)),
            (
                "ThePlayer".to_string(),
                MacroValue::Entity(player_entity_id(0)),
            ),
        ]
        .into(),
    );

    // Far from the detector: the chapter boot runs the thread, but `Wait` blocks it at once.
    world.sync_player(0, Vec3::new(1.0e6, 0.0, 0.0), true, 100.0);
    world.think_triggers(0.016, Vec3::new(1.0e6, 0.0, 0.0));
    assert_eq!(world.macros().variable(0, "Done"), None);

    // A tick where the player is inside the detector's own radius wakes the `Wait` (fed as a
    // per-tick poll, `crate::macros` module docs on `Input::Tick`) and the statement after it
    // runs within the same `think_triggers` call.
    world.sync_player(0, Vec3::new(20.0, 0.0, 0.0), true, 100.0);
    world.think_triggers(0.016, Vec3::new(20.0, 0.0, 0.0));
    assert_eq!(
        world.macros().variable(0, "Done"),
        Some(&MacroValue::Int(1))
    );
}

#[test]
fn players_only_lets_through_the_player_but_not_a_puppet_end_to_end() {
    let mut world = GameplayWorld::new();
    world.spawn_records(&[
        detector_record(1, [0.0, 0.0, 0.0], None, true, false, 2.0),
        Record {
            placement: Some(Transform::from_translation([0.0, 0.0, 0.0])),
            ..puppet_record(2, 100, 100, 0, 0)
        },
    ]);
    // The puppet sits inside the area too, but `ep_bPlayersOnly` must ignore it: only the
    // player (kept far away here) could ever activate it.
    assert_eq!(world.think_triggers(0.016, Vec3::new(1.0e6, 0.0, 0.0)), 0);
    let (_, area) = world.trigger_areas().next().unwrap();
    assert_eq!(area.last_activator, None, "the puppet never touches it");
    assert_eq!(
        world.think_triggers(0.016, Vec3::ZERO),
        1,
        "the player does"
    );
}

#[test]
fn player_queries_are_deterministic_across_two_fresh_runs() {
    fn run() -> (Option<EntityId>, Vec<EntityId>, Vec<EntityId>) {
        let mut world = GameplayWorld::new();
        world.sync_player(0, Vec3::new(3.0, 0.0, 4.0), true, 100.0);
        world.sync_player(1, Vec3::new(0.0, 0.0, 1.0), true, 100.0);
        world.spawn_records(&[
            puppet_record(1, 100, 100, 0, 0),
            Record {
                placement: Some(Transform::from_translation([0.0, 0.0, 2.0])),
                ..puppet_record(2, 100, 100, 0, 0)
            },
        ]);
        (
            world.closest_player(Vec3::ZERO, f32::MAX),
            world.players_in_range(Vec3::ZERO, f32::MAX),
            world.characters("", None, Some((Vec3::ZERO, 5.0))),
        )
    }
    assert_eq!(run(), run());
}

/// Names of the statically unsupported commands (T09-070 data-gated table below).
mod macro_census {
    use std::collections::BTreeMap;

    use ss2_sim::wld_macro::{BoolExpr, MacroBlock, MacroProgram, MacroStatement, ObjExpr};

    const SUPPORTED_ACTIONS: [&str; 40] = [
        "Recharge",
        "Deactivate",
        "RegisterCustomDetection",
        "UnregisterCustomDetection",
        // T09-072:
        "SpawnSimple",
        "SpawnGroup",
        "SpawnMaintainGroup",
        "RespawnByGroup",
        "SpawnOne",
        // T09-073 (by name only: some of these also exist on classes this slice does not
        // model, e.g. `Start`/`Stop`/`PlayAnim*` on cameras and static models):
        "PlayAnim",
        "PlayAnimWait",
        "PlayAnimLoop",
        "Start",
        "Stop",
        "Activate",
        "MarkDone",
        "MarkFulfilled",
        "SetCurrentBeacon",
        "AddBeacon",
        "SayNetricsa",
        "SayPlayer",
        "ShowNetricsaIcon",
        "HideNetricsaIcon",
        "EnableUsage",
        "PlayOnce",
        "PlayLooping",
        "StopLooping",
        // T09-081 (by name only, like the above): barrier and force fields, puppets and static
        // models, effects, and `PlayOnceWait`.
        "PlayOnceWait",
        "Enable",
        "Disable",
        "Disappear",
        "Appear",
        "EnableEmitting",
        "DisableEmitting",
        "Terminate",
        // T09-076 (puppets and static models):
        "ReportDamage",
        "BeInvulnerable",
        // T06-005 (the world-info entity's music):
        "SetMusic",
        "ForceMusic",
        "SetMusicVolume",
    ];
    const SUPPORTED_CALLS: [&str; 17] = [
        "GetLastActivator",
        // T09-072:
        "GetLastSpawned",
        "SpawnOne",
        // T09-071:
        "GetClosestPlayer",
        "GetAllPlayersInRange",
        "GetCharacters",
        "IsInside",
        // T09-076 (by name only: `IsDestroyed` also exists on static models, which this slice
        // does not model):
        "macGetHealth",
        "macGetNominalHealth",
        "macGetDistance",
        "macGetMembersCount",
        "macGetMemberIndex",
        "macIsMember",
        "macGetMember",
        "macAddToGroup",
        "macRemoveFromGroup",
        "IsDestroyed",
    ];

    #[derive(Default)]
    pub(super) struct Census {
        pub(super) unsupported: BTreeMap<String, usize>,
        pub(super) statements: usize,
    }

    impl Census {
        fn add(&mut self, what: String) {
            *self.unsupported.entry(what).or_insert(0) += 1;
        }

        fn obj(&mut self, e: &ObjExpr) {
            match e {
                ObjExpr::Call { object, name, .. } => {
                    if !SUPPORTED_CALLS.contains(&name.as_str()) {
                        self.add(format!("Call {name}"));
                    }
                    if let Some(o) = object {
                        self.obj(o);
                    }
                }
                ObjExpr::Assign { value, .. } | ObjExpr::Neg(value) => self.obj(value),
                ObjExpr::Arith { left, right, .. } => {
                    self.obj(left);
                    self.obj(right);
                }
                _ => {}
            }
        }

        fn cond(&mut self, c: &BoolExpr) {
            match c {
                BoolExpr::Event { events, .. } => events.iter().for_each(|(o, _)| self.obj(o)),
                BoolExpr::Time(e) | BoolExpr::Object(e) => self.obj(e),
                BoolExpr::Every(a) | BoolExpr::Not(a) | BoolExpr::Counter { inner: a, .. } => {
                    self.cond(a);
                }
                BoolExpr::Or(a, b) | BoolExpr::And(a, b) | BoolExpr::AndThen(a, b) => {
                    self.cond(a);
                    self.cond(b);
                }
                BoolExpr::Compare { left, right, .. } => {
                    self.obj(left);
                    self.obj(right);
                }
                BoolExpr::True | BoolExpr::False => {}
            }
        }

        fn block(&mut self, b: &MacroBlock) {
            for s in &b.statements {
                self.statements += 1;
                match s {
                    MacroStatement::Action { object, name, .. } => {
                        if !SUPPORTED_ACTIONS.contains(&name.as_str()) {
                            self.add(format!("Action {name}"));
                        }
                        self.obj(object);
                    }
                    MacroStatement::Wait(c) => self.cond(c),
                    MacroStatement::Assign { value, .. } => self.obj(value),
                    MacroStatement::SendEvent { object, .. }
                    | MacroStatement::Run { object, .. } => self.obj(object),
                    MacroStatement::If { clauses, otherwise } => {
                        for (c, b) in clauses {
                            self.cond(c);
                            self.block(b);
                        }
                        if let Some(b) = otherwise {
                            self.block(b);
                        }
                    }
                    MacroStatement::Foreach { body, .. } | MacroStatement::Block(body) => {
                        self.block(body);
                    }
                    MacroStatement::For {
                        init,
                        condition,
                        step,
                        body,
                    } => {
                        self.obj(init);
                        self.cond(condition);
                        self.obj(step);
                        self.block(body);
                    }
                    _ => {}
                }
            }
        }

        pub(super) fn program(&mut self, p: &MacroProgram) {
            for f in &p.functions {
                self.block(&f.body);
                for h in &f.handlers {
                    self.cond(&h.condition);
                    self.block(&h.body);
                }
            }
        }
    }
}

/// Data-gated (T09-070): every level of the install loaded and booted through the real
/// `GameplayWorld` path, then five seconds of script time with the player out of the way. The
/// table of the commonest unsupported commands — met at run time, and present anywhere in the
/// programs (static) — is what the next interpreter tasks should take on first.
#[test]
fn macro_scripts_over_the_campaign_load_boot_and_count_unsupported_commands() {
    use std::collections::{BTreeMap, BTreeSet};

    use ss2_sim::wld_macro::{ProgramRef, macro_program_file, macro_world};

    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    assert!(!levels.is_empty(), "the retail install has levels");

    let mut runtime: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_class: BTreeMap<String, usize> = BTreeMap::new();
    let mut census = macro_census::Census::default();
    let (mut levels_run, mut entities, mut instances, mut parsed, mut failed, mut executed) =
        (0, 0, 0, 0, 0, 0);
    // T09-072: every recognised spawner, and how many of them no loaded script ever names
    // (`GameplayWorld::spawners_unreferenced`; they stay idle, as in the original) — scripts
    // should reach the large majority of spawners, campaign wide.
    let mut total_spawners = 0usize;
    let mut total_unreferenced = 0usize;
    let mut levels_with_spawners_but_none_running = 0usize;
    let mut seen_mac: BTreeSet<String> = BTreeSet::new();
    for level in &levels {
        let Ok(wld_bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let mut world = GameplayWorld::new();
        if world.spawn_level(&wld_bytes).is_err() {
            continue;
        }
        world.resolve_macro_files(&vfs);
        let load = world.macro_load_report().clone();
        entities += load.entities;
        parsed += load.programs_parsed + load.files_loaded;
        failed += load.programs_failed + load.files_failed;
        // T09-071: a real (if arbitrary) player record, so `GetClosestPlayer`/
        // `GetAllPlayersInRange`/`GetCharacters` have an actual player to find, same spirit as
        // the player being "out of the way" (far from every detector) for the trigger-area test
        // this loop already runs.
        world.sync_player(0, Vec3::new(1.0e6, 1.0e6, 1.0e6), true, 100.0);
        for _ in 0..300 {
            world.think_triggers(1.0 / 60.0, Vec3::new(1.0e6, 1.0e6, 1.0e6));
        }
        levels_run += 1;
        instances += world.macros().instance_count();
        executed += world.macros().executed();
        for (k, v) in world.macros().unsupported() {
            *runtime.entry(k.clone()).or_insert(0) += v;
        }
        for (k, v) in world.unsupported_actions_by_class() {
            *by_class.entry(k.clone()).or_insert(0) += v;
        }
        let spawners_here = world.spawner_count();
        total_spawners += spawners_here;
        total_unreferenced += world.spawners_unreferenced();
        if spawners_here > 0 && world.running_spawner_count() == 0 {
            levels_with_spawners_but_none_running += 1;
        }
        let Ok(mw) = macro_world(&wld_bytes) else {
            continue;
        };
        for p in mw.programs.values().flatten() {
            census.program(p);
        }
        for e in &mw.entities {
            let ProgramRef::File(path) = &e.program else {
                continue;
            };
            if !seen_mac.insert(path.clone()) {
                continue;
            }
            let bytes = ss2_vfs::VfsPath::new(path)
                .ok()
                .and_then(|vp| vfs.read(&vp).ok());
            if let Some(Ok(p)) = bytes.map(|b| macro_program_file(&b)) {
                census.program(&p);
            }
        }
    }
    let top = |m: &BTreeMap<String, usize>| {
        let mut v: Vec<(&String, &usize)> = m.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        v.into_iter()
            .take(25)
            .map(|(k, n)| format!("  {n:>5}  {k}"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    eprintln!(
        "Runtime unsupported actions by target class (top 25 of {} kinds):
{}",
        by_class.len(),
        top(&by_class)
    );
    let static_total: usize = census.unsupported.values().sum();
    eprintln!(
        "T09-070 macro scripts over {levels_run} levels: {entities} macro entities, {instances} \
         booted instances, programs parsed {parsed} (failed {failed}); {executed} statements \
         executed in 5 s of script time.\nRuntime unsupported (top 25 of {} kinds):\n{}\n\
         Static: {static_total} unsupported command uses among {} statements (top 25 of {} \
         kinds):\n{}",
        runtime.len(),
        top(&runtime),
        census.statements,
        census.unsupported.len(),
        top(&census.unsupported),
    );
    assert!(levels_run > 0, "at least one level ran");
    assert_eq!(failed, 0, "every macro program parses");

    // T09-072: the spawner commands were T09-070's own largest unsupported share
    // (`docs/roadmap/T09-gameplay.md`'s T09-070 line: "led by the spawner commands"). Every
    // script that actually runs one of these now gets a real spawner, not an unsupported count —
    // checked loosely (at most a couple of stray uses tolerated, same spirit as
    // `mechanism-classes-spawners.md`'s own documented single corrupted record elsewhere in this
    // data) rather than a hard zero, since a call on a `NULL`/unbound target (this engine's own
    // `MacroValue::entity()` refusing it) is a property of that one script, not of the routing.
    for kind in [
        "Action SpawnSimple",
        "Action SpawnGroup",
        "Action SpawnMaintainGroup",
        "Action RespawnByGroup",
        "Action SpawnOne",
        "Call GetLastSpawned",
        "Call SpawnOne",
    ] {
        let n = runtime.get(kind).copied().unwrap_or(0);
        eprintln!("T09-072: {kind} still unsupported at runtime: {n}");
        assert!(
            n <= 2,
            "{kind} should be routed to a real spawner now, not counted as unsupported ({n})"
        );
    }

    // T09-072: scripts should name the large majority of spawners (the rest stay idle, as in the
    // original: nothing but a script command starts a spawner). Many levels legitimately end the
    // short run with every spawner idle, waiting for the player to reach a trigger.
    eprintln!(
        "T09-072: {total_spawners} spawners recognised, {total_unreferenced} left idle \
         (no script ever names them); {levels_with_spawners_but_none_running} level(s) with \
         spawners end the run with none running"
    );
    assert!(
        total_spawners == 0 || total_unreferenced * 4 < total_spawners,
        "scripts should name the large majority of spawners across the whole campaign"
    );

    // T09-073: the level-flow commands (`crate::entities::level_flow`). What remains under these
    // names at runtime belongs to classes this slice does not model (cameras, static models and
    // puppets for `PlayAnim*`).
    let flow_names = [
        "PlayAnim",
        "PlayAnimWait",
        "PlayAnimLoop",
        "Start",
        "Stop",
        "Activate",
        "MarkDone",
        "MarkFulfilled",
        "SetCurrentBeacon",
        "AddBeacon",
        "SayNetricsa",
        "SayPlayer",
        "ShowNetricsaIcon",
        "HideNetricsaIcon",
        "EnableUsage",
        "PlayOnce",
        "PlayLooping",
        "StopLooping",
        "PlayOnceWait",
        "Enable",
        "Disable",
        "Disappear",
        "Appear",
        "EnableEmitting",
        "DisableEmitting",
        "Terminate",
    ];
    let flow_left: usize = flow_names
        .iter()
        .map(|n| runtime.get(&format!("Action {n}")).copied().unwrap_or(0))
        .sum();
    for n in flow_names {
        let c = runtime.get(&format!("Action {n}")).copied().unwrap_or(0);
        if c > 0 {
            eprintln!("T09-073: Action {n} still unsupported at runtime: {c}");
        }
    }
    eprintln!(
        "T09-073: level-flow commands still unsupported at runtime: {flow_left} (216 before          T09-073 on the same names; run-time unsupported total {})",
        runtime.values().sum::<usize>()
    );
    // T09-081: barrier and force fields (`Enable`/`Disable`: 14 runtime uses before, all on those
    // two classes), `Disappear`/`Appear` (13 before) and the effect/sound commands are all handled
    // on the classes the campaign calls them on.
    for kind in [
        "Action Enable",
        "Action Disable",
        "Action Disappear",
        "Action Appear",
        "Action PlayOnceWait",
        "Action EnableEmitting",
        "Action DisableEmitting",
        "Action Terminate",
    ] {
        let n = runtime.get(kind).copied().unwrap_or(0);
        assert_eq!(n, 0, "{kind} should be routed now");
    }
    // T09-071: `GetClosestPlayer`/`GetAllPlayersInRange`/`GetCharacters` were T09-070's own next
    // runtime-unsupported commands after the spawner ones (`docs/roadmap/T09-gameplay.md`'s
    // T09-071 line); `WorldHost::call` answers all three unconditionally (no `?` on the target),
    // so every runtime use is now routed, not counted — strict zero.
    for kind in [
        "Call GetClosestPlayer",
        "Call GetAllPlayersInRange",
        "Call GetCharacters",
    ] {
        let n = runtime.get(kind).copied().unwrap_or(0);
        eprintln!("T09-071: {kind} still unsupported at runtime: {n}");
        assert_eq!(n, 0, "{kind} should always be answered now");
    }
    // T09-076: `IsInside` was 250 runtime-unsupported uses, all of them the same retail door
    // script (`Player = GetClosestPlayer(DoorLocator, 10); DoorLocator.IsInside(Player)`) with the
    // player far away, so the probe was NULL; the original answers false for a null handle.
    // With the other query and state functions of `entities_queries` (health getters, distance,
    // `BeInvulnerable`, the group helpers) none of them is left; 922 runtime-unsupported uses in
    // all before this task, so the table now only holds what other tasks own (generic motors
    // T07-058, animations T09-080, music T06-005, ...).
    for kind in [
        "Call IsInside",
        "Call macGetHealth",
        "Call macGetNominalHealth",
        "Call macGetDistance",
        "Call macGetMembersCount",
        "Call macRemoveFromGroup",
    ] {
        let n = runtime.get(kind).copied().unwrap_or(0);
        eprintln!("T09-076: {kind} still unsupported at runtime: {n}");
        assert_eq!(n, 0, "{kind} should be answered now");
    }
    // `BeInvulnerable` is taken by every puppet; the one use left is on a script variable that is
    // NULL when it runs (a `GetLastSpawned` before anything spawned), which has no entity to
    // act on and stays counted.
    let be_invulnerable = runtime.get("Action BeInvulnerable").copied().unwrap_or(0);
    assert!(
        be_invulnerable <= 1,
        "BeInvulnerable left over: {be_invulnerable}"
    );
    // `ReportDamage` is taken by puppets and static models; what is left is the 4 uses on a class
    // this engine does not place at all.
    let report_damage = runtime.get("Action ReportDamage").copied().unwrap_or(0);
    assert!(
        report_damage <= 4,
        "ReportDamage left over: {report_damage}"
    );
    let total: usize = runtime.values().sum();
    eprintln!("T09-076: run-time unsupported total {total} (922 before)");
    assert!(total <= 235, "run-time unsupported uses went up: {total}");
}

// ---- T07-012: mechanisms (doors and animated movers) --------------------------------------
// `crate::mechanisms` module docs.

/// An `SDoorEntity` record (T07-012: `crate::entities::register`'s own door bindings).
fn door_record(
    id: u32,
    position: [f32; 3],
    locked: bool,
    closing_delay: f32,
    players_only: bool,
    open_anim: &str,
) -> Record {
    Record {
        placement: Some(Transform::from_translation(position)),
        ..Record::new(id, "SDoorEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Door".into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SDoorProperties", "13", RecordValue::Int(i64::from(locked)))
    .member(
        "SDoorProperties",
        "8",
        RecordValue::Float(closing_delay.into()),
    )
    .member(
        "SDoorProperties",
        "17",
        RecordValue::Int(i64::from(players_only)),
    )
    .member("SDoorProperties", "9", RecordValue::Text(open_anim.into()))
}

/// An `SAnimatedMoverEntity` record (T07-012).
fn mover_record(id: u32, position: [f32; 3], animation: &str) -> Record {
    Record {
        placement: Some(Transform::from_translation(position)),
        ..Record::new(id, "SAnimatedMoverEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Mover".into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member(
        "SAnimatedMoverProperties",
        "1",
        RecordValue::Text(animation.into()),
    )
}

#[test]
fn spawning_a_door_record_builds_a_closed_unlocked_door_with_its_own_closing_delay() {
    let mut world = GameplayWorld::new();
    world.spawn_records(&[door_record(1, [1.0, 0.0, 2.0], false, 1.5, true, "Open")]);
    assert_eq!(world.door_count(), 1);
    assert_eq!(world.doors_with_open_anim(), 1);
    let (id, door) = world.doors().next().unwrap();
    assert_eq!(door.state, DoorState::Closed);
    assert!(!door.locked);
    assert_eq!(door.closing_delay, 1.5);
    assert!(door.players_only);
    let _ = id;
}

#[test]
fn a_door_with_no_open_anim_is_still_spawned_but_not_counted_as_resolved() {
    let mut world = GameplayWorld::new();
    world.spawn_records(&[door_record(1, [0.0, 0.0, 0.0], false, 1.0, false, "")]);
    assert_eq!(world.door_count(), 1);
    assert_eq!(world.doors_with_open_anim(), 0);
}

/// A door opens on a trigger and its collision clears (T07-012's own priority test): a detector
/// area targeting the door delivers `OnHullTouched`'s own `GameEvent::Trigger`
/// (`GameplayWorld::classify_delivered`), which this slice now actually routes into
/// [`GameplayWorld::door_touch`] instead of only counting it as unsupported.
#[test]
fn door_collision_is_off_until_turned_on() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[door_record(1, [5.0, 0.0, 0.0], false, 1.0, false, "Open")]);
    let door_id = report.entities[0].1.unwrap();
    let has = |w: &GameplayWorld| {
        w.colliders()
            .iter()
            .any(|c| c.id == ColliderId(door_id.to_u64()))
    };
    assert!(!has(&world), "undrawn doors never block (T07-055)");
    world.set_door_collision(true);
    assert!(has(&world));
}

/// `SDoorProperties.1` (`ep_pmcModel`) resolves to a plain file path the same way any other
/// file-backed reference does (T07-055, `register`'s own door binding) — `ss2-app`'s
/// `door_render` reads [`GameplayWorld::door_placement`]'s own `model_path` straight off this,
/// no `.ep` indirection needed.
#[test]
fn a_door_s_model_path_resolves_from_its_own_record() {
    let mut world = GameplayWorld::new();
    let record = door_record(1, [1.0, 0.0, 2.0], false, 1.0, false, "Open").member(
        "SDoorProperties",
        "1",
        RecordValue::File("Content/SeriousSam2/Models/Doors/Door.mdl".into()),
    );
    let report = world.spawn_records(&[record]);
    let door_id = report.entities[0].1.unwrap();
    let placement = world.door_placement(door_id).expect("the door was spawned");
    assert_eq!(
        placement.model_path.as_deref(),
        Some("Content/SeriousSam2/Models/Doors/Door.mdl")
    );
    assert_eq!(placement.open_anim.as_deref(), Some("Open"));
}

/// A door with no `ep_pmcModel` member at all still spawns, just with no model path to draw
/// (T07-055: simulated either way, module docs on [`DoorRuntime`]).
#[test]
fn a_door_with_no_model_member_resolves_no_model_path() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[door_record(1, [0.0, 0.0, 0.0], false, 1.0, false, "Open")]);
    let door_id = report.entities[0].1.unwrap();
    assert_eq!(world.door_placement(door_id).unwrap().model_path, None);
}

/// T07-055's own "but only for doors that have a drawn model": [`GameplayWorld::
/// set_door_model_resolved`] gates [`GameplayWorld::colliders`] independently of the master
/// [`GameplayWorld::set_door_collision`] switch — a door explicitly marked as having no drawn
/// model never blocks even while the switch is on, and marking it resolved again restores it.
#[test]
fn collision_is_on_only_for_doors_marked_as_drawn() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[
        door_record(1, [5.0, 0.0, 0.0], false, 1.0, false, "Open"),
        door_record(2, [9.0, 0.0, 0.0], false, 1.0, false, "Open"),
    ]);
    let drawn = report.entities[0].1.unwrap();
    let undrawn = report.entities[1].1.unwrap();
    world.set_door_anim_len(drawn, 1.0);
    world.set_door_anim_len(undrawn, 1.0);
    world.set_door_collision(true);
    world.set_door_model_resolved(drawn, true);
    world.set_door_model_resolved(undrawn, false);
    let blocks = |w: &GameplayWorld, id: EntityId| {
        w.colliders()
            .iter()
            .any(|c| c.id == ColliderId(id.to_u64()))
    };
    assert!(blocks(&world, drawn), "a door marked as drawn should block");
    assert!(
        !blocks(&world, undrawn),
        "a door marked as not drawn must never block, even with collision on"
    );
    // Resolving it later (a slow-loading model finishing) restores its own collision.
    world.set_door_model_resolved(undrawn, true);
    assert!(blocks(&world, undrawn));
}

/// Half-extents resolved from a real model's own bind-pose bounds (T07-055) replace the generic
/// slab for exactly that door; an invalid extent (non-finite or non-positive on any axis) is
/// ignored rather than corrupting the collider.
#[test]
fn collider_half_extents_can_be_overridden_per_door() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[door_record(1, [0.0, 0.0, 0.0], false, 1.0, false, "Open")]);
    let door_id = report.entities[0].1.unwrap();
    world.set_door_anim_len(door_id, 1.0);
    world.set_door_collision(true);
    world.set_door_collider_half_extents(door_id, Vec3::new(2.0, 3.0, 0.5));
    let collider = world
        .colliders()
        .into_iter()
        .find(|c| c.id == ColliderId(door_id.to_u64()))
        .expect("the door should collide");
    assert_eq!(
        collider.shape,
        Shape::Box {
            half_extents: Vec3::new(2.0, 3.0, 0.5)
        }
    );
    // An invalid extent (zero on an axis) is ignored: the box stays as it was.
    world.set_door_collider_half_extents(door_id, Vec3::new(1.0, 0.0, 1.0));
    let collider = world
        .colliders()
        .into_iter()
        .find(|c| c.id == ColliderId(door_id.to_u64()))
        .unwrap();
    assert_eq!(
        collider.shape,
        Shape::Box {
            half_extents: Vec3::new(2.0, 3.0, 0.5)
        }
    );
}

#[test]
fn a_door_opens_on_a_trigger_and_its_collision_clears() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[
        door_record(1, [5.0, 0.0, 0.0], false, 1.0, false, "Open"),
        detector_record(2, [5.0, 0.0, 0.0], Some(1), false, false, 3.0),
    ]);
    let door_id = report.entities[0].1.unwrap();
    world.set_door_anim_len(door_id, 1.0);
    world.set_door_collision(true);
    // Blocking before anything touches it.
    assert!(
        world
            .colliders()
            .iter()
            .any(|c| c.id == ColliderId(door_id.to_u64()))
    );
    // The detector's own hull is at the door's own position: a toucher there fires at once.
    world.think_triggers(0.0, Vec3::new(5.0, 0.0, 0.0));
    assert_eq!(world.door(door_id).unwrap().state, DoorState::Opening);
    world.think_mechanisms(1.0);
    assert_eq!(world.door(door_id).unwrap().state, DoorState::Open);
    assert!(
        !world
            .colliders()
            .iter()
            .any(|c| c.id == ColliderId(door_id.to_u64())),
        "a fully open door's collider is gone from the dynamic set"
    );
}

/// A door's own detection hull (`spawn_records`'s own sphere, module docs on
/// `DOOR_DETECTION_RADIUS`) opens it by player proximity alone, with no detector pointing at it.
#[test]
fn a_door_auto_opens_when_a_player_walks_up_to_it() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[door_record(1, [0.0, 0.0, 0.0], false, 1.0, false, "Open")]);
    let door_id = report.entities[0].1.unwrap();
    assert_eq!(world.door(door_id).unwrap().state, DoorState::Closed);
    world.think_triggers(0.0, Vec3::new(0.5, 0.0, 0.0));
    assert_eq!(world.door(door_id).unwrap().state, DoorState::Opening);
}

/// Owner, live play of `1_8_bossarena`: a door opens on every touch, not only the first. It
/// closes after its delay once nobody is at it, opens again when somebody comes, and stays open
/// while somebody stands at it.
#[test]
fn a_door_opens_again_each_time_it_is_walked_up_to() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[door_record(1, [0.0, 0.0, 0.0], false, 1.0, false, "Open")]);
    let door_id = report.entities[0].1.unwrap();
    let state = |world: &GameplayWorld| world.door(door_id).unwrap().state;
    let near = Vec3::new(0.5, 0.0, 0.0);
    let far = Vec3::new(50.0, 0.0, 0.0);
    let step = |world: &mut GameplayWorld, at: Vec3, seconds: f32| {
        for _ in 0..(seconds * 60.0) as usize {
            world.think_triggers(1.0 / 60.0, at);
            world.think_mechanisms(1.0 / 60.0);
        }
    };
    for round in 0..3 {
        step(&mut world, near, 0.1);
        assert_eq!(state(&world), DoorState::Opening, "round {round}");
        // Somebody stays in the doorway well past the closing delay: it stays open.
        step(&mut world, near, 4.0);
        assert_eq!(state(&world), DoorState::Open, "round {round}");
        // Gone: it closes after its delay and its closing.
        step(&mut world, far, 3.0);
        assert_eq!(state(&world), DoorState::Closed, "round {round}");
    }
}

/// T09-158: a door with a detector on neither side has no detection hull: only a script opens it.
#[test]
fn a_door_with_no_detector_side_does_not_open_when_walked_up_to() {
    let mut world = GameplayWorld::new();
    let door = door_record(1, [0.0, 0.0, 0.0], false, 1.0, false, "Open")
        .member("SDoorProperties", "2", RecordValue::Int(0))
        .member("SDoorProperties", "3", RecordValue::Int(0));
    let report = world.spawn_records(&[door]);
    let door_id = report.entities[0].1.unwrap();
    world.think_triggers(0.0, Vec3::new(0.5, 0.0, 0.0));
    assert_eq!(world.door(door_id).unwrap().state, DoorState::Closed);
    world.door_open(door_id);
    assert_eq!(world.door(door_id).unwrap().state, DoorState::Opening);
}

/// A script command (`Open`) opens a door, routed the same way `SpawnSimple` reaches a spawner
/// (T07-012, `macro_glue::WorldHost::action`/`door_action`).
#[test]
fn the_open_script_command_opens_a_door() {
    use crate::macros::{ActionOutcome, MacroValue};

    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[door_record(1, [0.0, 0.0, 0.0], false, 1.0, false, "Open")]);
    let door_id = report.entities[0].1.unwrap();
    let outcome = world.action_for_test(MacroValue::Entity(door_id), "Open", &[]);
    assert_eq!(outcome, ActionOutcome::Done);
    assert_eq!(world.door(door_id).unwrap().state, DoorState::Opening);
    assert!(world.door(door_id).unwrap().locked, "Open also locks it");
}

/// A script command (`PlayAnimLoop`) starts an animated mover (T07-012).
#[test]
fn the_play_anim_loop_script_command_starts_a_mover() {
    use crate::macros::{ActionOutcome, MacroValue};

    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[mover_record(1, [0.0, 0.0, 0.0], "AnimatedMover")]);
    let mover_id = report.entities[0].1.unwrap();
    assert_eq!(world.mover_count(), 1);
    assert_eq!(world.movers_with_animation(), 1);
    let outcome = world.action_for_test(MacroValue::Entity(mover_id), "PlayAnimLoop", &[]);
    assert_eq!(outcome, ActionOutcome::Done);
    assert_eq!(world.mover(mover_id).unwrap().state, MoverState::Moving);
    assert!(world.mover(mover_id).unwrap().looping);
}

/// A detector/trigger targeting a mover's `OnTrigger` starts it (section 8), the same delivery
/// path as a door's.
#[test]
fn a_trigger_targeting_a_mover_starts_it() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[
        mover_record(1, [0.0, 0.0, 0.0], "AnimatedMover"),
        detector_record(2, [0.0, 0.0, 0.0], Some(1), false, false, 3.0),
    ]);
    let mover_id = report.entities[0].1.unwrap();
    assert_eq!(world.mover(mover_id).unwrap().state, MoverState::Idle);
    world.think_triggers(0.0, Vec3::new(0.0, 0.0, 0.0));
    assert_eq!(world.mover(mover_id).unwrap().state, MoverState::Moving);
}

/// Ticking a whole [`GameplayWorld`] with doors and movers from the same start is deterministic
/// (no `HashMap`, no wall clock: `AGENTS.md`'s own sim-safety rule, checked end to end here rather
/// than only inside `crate::mechanisms`'s own unit tests).
#[test]
fn mechanism_ticking_through_the_whole_world_is_deterministic() {
    let records = [
        door_record(1, [0.0, 0.0, 0.0], false, 1.0, false, "Open"),
        mover_record(2, [1.0, 0.0, 0.0], "AnimatedMover"),
    ];
    let mut a = GameplayWorld::new();
    let mut b = GameplayWorld::new();
    let ra = a.spawn_records(&records);
    let rb = b.spawn_records(&records);
    let (door_a, mover_a) = (ra.entities[0].1.unwrap(), ra.entities[1].1.unwrap());
    let (door_b, mover_b) = (rb.entities[0].1.unwrap(), rb.entities[1].1.unwrap());
    a.door_touch(door_a);
    b.door_touch(door_b);
    a.mover_play_loop(mover_a, 2.0);
    b.mover_play_loop(mover_b, 2.0);
    for dt in [0.016, 0.3, 0.9, 1.4, 0.016] {
        a.think_mechanisms(dt);
        b.think_mechanisms(dt);
        assert_eq!(a.door(door_a).unwrap(), b.door(door_b).unwrap());
        assert_eq!(a.mover(mover_a).unwrap(), b.mover(mover_b).unwrap());
    }
}

/// Data-gated (`ss2_testkit::require_game_data!()`): counts doors and animated movers across the
/// whole campaign and how many of each resolve a usable animation identifier straight off their
/// own record (module docs on [`GameplayWorld::doors_with_open_anim`]/
/// [`GameplayWorld::movers_with_animation`] — not by loading a model, this crate has no loader).
#[test]
fn doors_and_movers_are_counted_per_level_across_the_campaign() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    assert!(!levels.is_empty(), "the install has no levels");

    let (mut total_doors, mut total_doors_resolved) = (0usize, 0usize);
    let (mut total_movers, mut total_movers_resolved) = (0usize, 0usize);
    let mut levels_with_doors = 0usize;
    let mut levels_with_movers = 0usize;
    for level in &levels {
        let Ok(wld_bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let mut world = GameplayWorld::new();
        if world.spawn_level(&wld_bytes).is_err() {
            continue;
        }
        if world.door_count() > 0 {
            levels_with_doors += 1;
        }
        if world.mover_count() > 0 {
            levels_with_movers += 1;
        }
        total_doors += world.door_count();
        total_doors_resolved += world.doors_with_open_anim();
        total_movers += world.mover_count();
        total_movers_resolved += world.movers_with_animation();
    }
    eprintln!(
        "T07-012: {total_doors} doors in {levels_with_doors} level(s) \
         ({total_doors_resolved} resolve an open animation id); {total_movers} animated movers \
         in {levels_with_movers} level(s) ({total_movers_resolved} resolve an animation id), \
         across {} levels",
        levels.len()
    );
    // `mechanism-classes-movers.md`'s own retail counts: 176 doors in 33 worlds, 277 movers in 39
    // — this install's own campaign subset is not required to match exactly (a demo/partial
    // install, or a different edition), only to find a comparable number of each, resolving.
    assert!(total_doors > 0, "no doors spawned anywhere in the campaign");
    assert!(
        total_movers > 0,
        "no animated movers spawned anywhere in the campaign"
    );
    assert_eq!(
        total_doors_resolved, total_doors,
        "every spawned door should carry a non-empty ep_idOpenAnim, per the spec's own invariant"
    );
}

// ---- enemy sight, reach and dormant spawner templates ------------------------------------------

/// A big static wall across `z`, facing both ways.
fn wall_world(z: f32) -> QueryWorld {
    use ss2_physics::query::PhysMaterialId;
    use ss2_physics::spatial::TriMesh;
    let v = [
        Vec3::new(-50.0, -50.0, z),
        Vec3::new(50.0, -50.0, z),
        Vec3::new(50.0, 50.0, z),
        Vec3::new(-50.0, 50.0, z),
    ];
    let mut w = QueryWorld::new();
    w.set_static(
        TriMesh::new(&v, &[0, 1, 2, 0, 2, 3]).unwrap(),
        vec![PhysMaterialId(0); 2],
    )
    .unwrap();
    w
}

fn melee_only_profile() -> EnemyAttackProfile {
    EnemyAttackProfile {
        chase_speed: 8.0,
        melee: Some(MeleeAttack {
            range: 3.0,
            damage: 15.0,
        }),
        shoot: None,
        knockout: None,
    }
}

/// How many melee attacks `world` fires over `seconds` of 60 Hz ticks against a fixed foe.
fn melee_events(world: &mut GameplayWorld, physics: &QueryWorld, foe: Vec3, seconds: f32) -> usize {
    let profile = AiProfile::default();
    let mut fired = world
        .wait_out_reaction_delay(physics, &[foe], &profile)
        .iter()
        .filter(|e| matches!(e.kind, AttackKind::Melee { .. }))
        .count();
    for _ in 0..(seconds * 60.0) as usize {
        fired += world
            .think_ai(physics, &[foe], &profile, 1.0 / 60.0)
            .iter()
            .filter(|e| matches!(e.kind, AttackKind::Melee { .. }))
            .count();
    }
    fired
}

/// The bug behind "once an enemy saw me I start dying just by walking": the blackboard keeps the
/// foe for 60 s and steers to its last-seen point, and the attack test used that point too, so a
/// puppet standing where it last saw the player kept "hitting" them wherever they had gone since.
/// A puppet that has lost sight of its foe must not attack.
#[test]
fn a_puppet_that_lost_sight_of_its_foe_never_attacks_the_last_seen_point() {
    let profile = AiProfile::default();
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(500, 100, 100, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().position = Vec3::ZERO;
    world.puppet_mut(id).unwrap().attack = Some(melee_only_profile());
    let wall = wall_world(-5.0);

    // In front of the wall and well inside melee reach: seen, so it attacks (control).
    let near = Vec3::new(0.0, 1.0, -2.0);
    world.wait_out_reaction_delay(&wall, &[near], &profile);
    assert_eq!(
        world.think_ai(&wall, &[near], &profile, 1.0 / 60.0).len(),
        1
    );

    // The player is now behind the wall, far away. The puppet is still inside engage range of
    // the *last-seen* point, but sees nothing: no attack, however long it stands there.
    let behind = Vec3::new(0.0, 1.0, -30.0);
    assert_eq!(melee_events(&mut world, &wall, behind, 10.0), 0);
    let bb = &world.puppet(id).unwrap().blackboard;
    assert!(bb.foe.is_some() && !bb.foe_seen_on_last_test);
}

/// The band test is horizontal only (`brain-movement.md` 2.1), so a melee blow also needs real
/// 3-D reach: a puppet a storey below the player must not hit.
#[test]
fn a_melee_attack_needs_real_three_dimensional_reach() {
    let empty = QueryWorld::new();
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(501, 100, 100, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().position = Vec3::ZERO;
    world.puppet_mut(id).unwrap().attack = Some(melee_only_profile());

    let one_floor_up = Vec3::new(0.5, 12.0, 0.0);
    assert_eq!(melee_events(&mut world, &empty, one_floor_up, 3.0), 0);

    let same_floor = Vec3::new(0.5, 1.7, 0.0);
    assert!(
        melee_events(&mut world, &empty, same_floor, 3.0) >= 2,
        "the same horizontal distance on the same floor does hit, once per cooldown"
    );
}

/// Control for the two tests above: a foe behind a wall from the very start is never attacked.
#[test]
fn a_puppet_never_attacks_a_foe_it_has_not_seen() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(502, 100, 100, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().position = Vec3::ZERO;
    world.puppet_mut(id).unwrap().attack = Some(melee_only_profile());
    let wall = wall_world(-1.5);
    let behind = Vec3::new(0.0, 1.0, -2.0); // 2 m away horizontally, wall between
    assert_eq!(melee_events(&mut world, &wall, behind, 5.0), 0);
    assert_eq!(world.puppet(id).unwrap().blackboard.foe, None);
}

/// A placed puppet that a spawner owns is a dormant template (`docs/re/brain-assignment.md` 1):
/// not live at load, but still the record the spawner copies from once a script starts it.
#[test]
fn a_placed_puppet_a_spawner_owns_is_a_dormant_template_not_a_live_puppet() {
    let mut world = GameplayWorld::new();
    let spawner = spawner_record(
        100,
        [5.0, 0.0, 0.0],
        200,
        SpawnerSpec {
            ct_total: 2,
            ct_group: 1,
            delay_initial: 0.0,
            delay_single: 0.5,
            delay_group: 0.0,
            delay_death: 0.0,
            limit_type: 3,
        },
    );
    // What the retail data stores on an owned template: its own spawner link (`SPuppetEntity.30`).
    let template = puppet_record(200, 100, 100, 0, 0).member(
        "SPuppetEntity",
        "30",
        RecordValue::Ref(Some(100)),
    );
    // A multi-spawner template (`SPuppetEntity.40`) is dormant too.
    let multi_template =
        puppet_record(201, 100, 100, 0, 0).member("SPuppetEntity", "40", RecordValue::Int(1));
    let free = puppet_record(202, 100, 100, 0, 0);
    let report = world.spawn_records(&[spawner, template, multi_template, free]);
    let spawner_id = report.entities[0].1.unwrap();

    assert_eq!(
        world.puppet_count(),
        1,
        "only the free puppet is live at load"
    );
    assert_eq!(world.dormant_puppet_templates(), 2);
    assert_eq!(world.spawner_count(), 1);

    // Starting the spawner still makes live copies from the template record.
    let effective = Effective::new(
        DifficultyTable::PC.get(Difficulty::Normal),
        &CoopScaling::NONE,
        1,
    )
    .unwrap();
    assert!(world.trigger_spawner_simple(spawner_id, &effective));
    for _ in 0..20 {
        world.think_spawners(0.25);
    }
    assert!(
        world.puppet_count() >= 2,
        "the spawner made at least one live puppet from the dormant template"
    );
}

/// The same for a placed item pickup: a spawner-owned one is a template, not lying on the floor.
#[test]
fn a_placed_item_a_spawner_owns_is_not_a_live_pickup() {
    let mut world = GameplayWorld::new();
    let owned = item_record(300, "SHealthItemMEntity", [0.0, 0.0, 0.0]).member(
        "SBaseItemEntity",
        "30",
        RecordValue::Ref(Some(999)),
    );
    let free = item_record(301, "SHealthItemMEntity", [4.0, 0.0, 0.0]);
    world.spawn_records(&[owned, free]);
    assert_eq!(world.item_count(), 1);
    assert_eq!(world.dormant_item_templates(), 1);
}

/// A placed prop a spawner owns (`SPropEntity.50`, or the multi-spawner flag `.52`) is a template
/// too; a free prop is not counted.
#[test]
fn a_placed_prop_a_spawner_owns_is_counted_as_a_dormant_template() {
    let mut world = GameplayWorld::new();
    let owned =
        Record::new(400, "SPropEntity").member("SPropEntity", "50", RecordValue::Ref(Some(999)));
    let multi = Record::new(401, "SPropEntity").member("SPropEntity", "52", RecordValue::Int(1));
    let free = Record::new(402, "SPropEntity").member("SPropEntity", "50", RecordValue::Ref(None));
    // A puppet's `.50` is not a spawner link: only the prop class reads that number as one.
    let not_a_prop = puppet_record(403, 100, 100, 0, 0).member(
        "SPuppetEntity",
        "50",
        RecordValue::Ref(Some(999)),
    );
    world.spawn_records(&[owned, multi, free, not_a_prop]);
    assert_eq!(world.dormant_prop_templates(), 2);
    assert_eq!(world.dormant_puppet_templates(), 0);
}

// ---- T07-057: animated mover envelopes and parenting -------------------------------------------

/// A `CStaticModelEntity` record parented to record `parent`, at `local` relative to it.
fn child_record(id: u32, parent: u32, local: [f32; 3]) -> Record {
    Record {
        parent: Some(parent),
        placement: Some(Transform::from_translation(local)),
        ..Record::new(id, "CStaticModelEntity")
    }
}

/// A one-second linear lift: `AnimatedMover` translation from the origin to `(0, 4, 0)`, no
/// rotation (`ss2_format_ans`'s own track shape, built directly: no `.wld` bytes needed).
fn lift_animation() -> ss2_format_ans::Animation {
    use ss2_format_ans::{Animation, Key, RotationTrack, TranslationTrack};
    Animation {
        name: "Up".into(),
        first_frame: 0,
        last_frame: 30,
        seconds_per_frame: 1.0 / 30.0,
        fps: 30.0,
        translations: vec![TranslationTrack {
            target: "AnimatedMover".into(),
            target_id: 1,
            inverse_bone_length: 0.0,
            keys: vec![
                Key {
                    frame: 0,
                    value: [0.0, 0.0, 0.0],
                },
                Key {
                    frame: 30,
                    value: [0.0, 4.0, 0.0],
                },
            ],
        }],
        rotations: vec![RotationTrack {
            target: "AnimatedMover".into(),
            target_id: 1,
            keys: vec![
                Key {
                    frame: 0,
                    value: [0.0, 0.0, 0.0, 1.0],
                },
                Key {
                    frame: 30,
                    value: [0.0, 0.0, 0.0, 1.0],
                },
            ],
        }],
        scalars: Vec::new(),
        events: Vec::new(),
    }
}

/// A placement the data parents to a mover follows the mover's envelope every tick
/// (`mechanism-classes-movers.md` section 3's "parent for other entities").
#[test]
fn a_child_placement_follows_its_mover_s_envelope() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[
        mover_record(1, [10.0, 0.0, 0.0], "Up"),
        child_record(2, 1, [1.0, 0.5, 0.0]),
    ]);
    let (mover, child) = (report.entities[0].1.unwrap(), report.entities[1].1.unwrap());
    assert_eq!(world.mover_child_count(), 1);
    assert_eq!(world.movers_with_envelope(), 0);
    world.set_mover_envelope(mover, lift_animation());
    assert_eq!(world.movers_with_envelope(), 1);
    let at = |w: &GameplayWorld, id| w.model.world_transform(id).unwrap().translation;
    // Idle: nothing moves, the child stays at default placement x local offset.
    world.think_mechanisms(0.5);
    assert_eq!(at(&world, child), [11.0, 0.5, 0.0]);
    world.mover_play(mover, 1.0);
    world.think_mechanisms(0.5);
    let up = at(&world, child);
    assert!((up[1] - 2.5).abs() < 1e-3, "half way up: {up:?}");
    assert_eq!(up[0], 11.0);
    assert!((world.mover_position(mover).unwrap().y - 2.0).abs() < 1e-3);
    world.think_mechanisms(5.0);
    assert!((at(&world, child)[1] - 4.5).abs() < 1e-3, "held at the top");
}

/// T09-623: a script that plays a clip and then asks for a placement that rides the mover (the
/// chapter teleport of `2_4`'s cable car) must find the mover where the clip puts it at once, not
/// where it stood before the next tick of the mechanisms.
#[test]
fn a_clip_that_has_just_started_is_placed_without_a_tick() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[
        mover_record(1, [10.0, 0.0, 0.0], "Up"),
        child_record(2, 1, [1.0, 0.5, 0.0]),
    ]);
    let (mover, child) = (report.entities[0].1.unwrap(), report.entities[1].1.unwrap());
    let mut anim = lift_animation();
    anim.translations[0].keys[0].value = [2.0, 0.0, 0.0];
    world.set_mover_envelope(mover, anim);
    let at = |w: &GameplayWorld, id| w.model.world_transform(id).unwrap().translation;
    world.think_mechanisms(0.1);
    assert_eq!(at(&world, child), [11.0, 0.5, 0.0], "idle: the default");
    world.mover_play(mover, 1.0);
    assert_eq!(at(&world, child), [11.0, 0.5, 0.0], "not placed yet");
    world.place_movers();
    assert_eq!(
        at(&world, child),
        [13.0, 0.5, 0.0],
        "at the clip's first pose"
    );
}

/// Two worlds fed the same envelope and ticks agree bit for bit.
#[test]
fn mover_envelope_placement_is_deterministic_through_the_whole_world() {
    let records = [
        mover_record(1, [0.0, 1.0, 0.0], "Up"),
        child_record(2, 1, [0.0, 0.0, 2.0]),
    ];
    let run = || {
        let mut w = GameplayWorld::new();
        let r = w.spawn_records(&records);
        let (m, c) = (r.entities[0].1.unwrap(), r.entities[1].1.unwrap());
        w.set_mover_envelope(m, lift_animation());
        w.mover_play_loop(m, 1.0);
        let mut seen = Vec::new();
        for dt in [0.016, 0.3, 0.9, 1.4, 0.016] {
            w.think_mechanisms(dt);
            seen.push(w.model.world_transform(c).unwrap());
        }
        seen
    };
    assert_eq!(run(), run());
}

/// Data-gated: every campaign mover whose `ep_peacAnimConfig` chain resolves gets an envelope,
/// and the data's parented children are counted (T07-057).
#[test]
fn movers_with_envelopes_and_parented_children_are_counted_across_the_campaign() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    let (mut movers, mut with_env, mut children, mut moved) = (0usize, 0usize, 0usize, 0usize);
    for level in &levels {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let mut world = GameplayWorld::new();
        if world.spawn_level(&bytes).is_err() {
            continue;
        }
        movers += world.mover_count();
        with_env += world.movers_with_envelope();
        children += world.mover_child_count();
        let ids: Vec<_> = world.movers().map(|(id, _)| id).collect();
        let start: Vec<_> = ids.iter().map(|&i| world.mover_position(i)).collect();
        for &id in &ids {
            world.mover_play_loop(id, world.mover_anim_len(id));
        }
        for _ in 0..30 {
            world.think_mechanisms(0.25);
        }
        moved += ids
            .iter()
            .zip(&start)
            .filter(|(i, s)| world.mover_position(**i) != **s)
            .count();
    }
    eprintln!(
        "T07-057: {movers} movers, {with_env} with a resolved envelope, {children} parented \
         children, {moved} moved after 7.5 s of play"
    );
    assert!(movers > 0 && with_env > 0, "no mover envelope resolved");
    assert!(moved > 0, "no mover ever moved");
}

// ---- the chapter chain (`entities_chapters.rs`, `chapter-restore.md` sections 3 and 5) --------

/// A world info naming `ids[0]` as its first chapter, three chapters `ids[0] -> ids[1] ->
/// ids[2]` (the last one with a next level path), and a macro entity at `script`.
fn chapter_chain_records(world_info: u32, ids: [u32; 3], script: u32) -> Vec<Record> {
    let mut out = vec![Record::new(world_info, "CWorldInfoEntity").member(
        "CWorldInfoEntity",
        "2",
        RecordValue::Ref(Some(ids[0])),
    )];
    for (k, &id) in ids.iter().enumerate() {
        let mut r = chapter_info_record(id, [k as f32 * 100.0, 0.0, 0.0], 100, 0);
        if let Some(&next) = ids.get(k + 1) {
            r = r.member("CChapterInfoEntity", "2", RecordValue::Ref(Some(next)));
        } else {
            r = r.member(
                "CChapterInfoEntity",
                "4",
                RecordValue::Text("Content/Levels/Next/Next.wld".into()),
            );
        }
        out.push(r);
    }
    out.push(Record::new(script, "CMacroEntity"));
    out
}

/// `Wait (event(Var.event))`.
fn wait_event(var: &str, event: &str) -> ss2_sim::wld_macro::MacroStatement {
    use ss2_sim::wld_macro::{BoolExpr, EventKind, MacroStatement, ObjExpr};
    MacroStatement::Wait(BoolExpr::Event {
        kind: EventKind::Single,
        events: vec![(ObjExpr::Var(var.into()), event.into())],
    })
}

/// `Var = 1`.
fn set_flag(var: &str) -> ss2_sim::wld_macro::MacroStatement {
    ss2_sim::wld_macro::MacroStatement::Assign {
        var: var.into(),
        value: ss2_sim::wld_macro::ObjExpr::Int(1),
    }
}

#[test]
fn the_current_chapter_gives_its_gear_and_counts_the_earlier_weapons() {
    let mut records = chapter_chain_records(1, [10, 11, 12], 20);
    for (k, record) in records[1..4].iter_mut().enumerate() {
        *record = record.clone().member(
            "CChapterInfoEntity",
            "en_ulWeaponsAddedToPlayer",
            RecordValue::Int(1 << (k + 2)),
        );
    }
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&records);
    let last = report.entities[3].1.unwrap();
    let weapons = |w: &GameplayWorld| w.current_chapter_start().unwrap().weapons;
    assert_eq!((weapons(&world), world.earlier_chapter_weapons()), (4, 0));
    assert!(world.set_start_chapter(last));
    world.start_first_chapter();
    assert_eq!(
        (weapons(&world), world.earlier_chapter_weapons()),
        (16, 4 | 8)
    );
}

/// T08-112: what a later chapter gives is read behind the loading screen too, not in the frame the chapter starts (the
/// weapon's data, its view model and the body's copy of it); for a client that joins or follows later, as for the host.
#[test]
fn the_weapons_of_every_chapter_are_among_the_level_s_weapons() {
    let mut records = chapter_chain_records(1, [10, 11, 12], 20);
    for (k, record) in records[1..4].iter_mut().enumerate() {
        *record = record.clone().member(
            "CChapterInfoEntity",
            "en_ulWeaponsAddedToPlayer",
            RecordValue::Int(1 << (k + 2)),
        );
    }
    let mut world = GameplayWorld::new();
    world.spawn_records(&records);
    let mut found = world.level_weapons();
    found.sort_unstable();
    found.dedup();
    assert_eq!(found, [2, 3, 4], "the first chapter's and the two after it");
}

#[test]
fn a_chosen_start_chapter_places_the_player_before_the_scripts_boot() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&chapter_chain_records(1, [10, 11, 12], 20));
    let last = report.entities[3].1.unwrap();
    assert!(
        world.current_chapter_placement().is_none(),
        "a level without a chosen chapter starts at its own start"
    );
    assert!(world.set_start_chapter(last));
    let place = world.current_chapter_placement().unwrap();
    assert!((place.position - Vec3::new(200.0, 0.0, 0.0)).length() < 1e-4);
    world.start_first_chapter();
    let booted = world.current_chapter_placement().unwrap();
    assert_eq!(booted.position, place.position);
}

#[test]
fn the_world_info_teleports_the_players_to_the_current_chapter() {
    use crate::macros::{ActionOutcome, MacroValue};

    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&chapter_chain_records(1, [10, 11, 12], 20));
    let info = report.entities[0].1.unwrap();
    let last = report.entities[3].1.unwrap();
    let script = report.entities[4].1.unwrap();
    world.music.world_info = Some(info);
    let ask = |world: &mut GameplayWorld, to: EntityId| {
        world.action_for_test(
            MacroValue::Entity(to),
            "TeleportPlayersToCurentChapter",
            &[],
        )
    };
    // Before a chapter is current there is nowhere to go; the command is still taken.
    assert_eq!(ask(&mut world, info), ActionOutcome::Done);
    assert!(!world.take_chapter_teleport());

    assert!(world.set_start_chapter(last));
    world.start_first_chapter();
    assert_eq!(ask(&mut world, info), ActionOutcome::Done);
    assert!(world.take_chapter_teleport(), "the players are sent");
    assert!(!world.take_chapter_teleport());
    let place = world.current_chapter_placement().unwrap();
    assert!((place.position - Vec3::new(200.0, 0.0, 0.0)).length() < 1e-4);

    // Only the world info has the command.
    assert_eq!(
        world.chapter_teleport_action(&[script], "TeleportPlayersToCurentChapter"),
        None
    );
}

#[test]
fn the_first_chapter_is_started_after_the_macro_boot_so_a_script_waiting_on_it_runs() {
    use crate::macros::MacroValue;

    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&chapter_chain_records(1, [10, 11, 12], 20));
    let chapter = |k: usize| report.entities[1 + k].1.unwrap();
    let script = report.entities[4].1.unwrap();
    assert_eq!(
        world.chapter_chain(),
        vec![chapter(0), chapter(1), chapter(2)]
    );
    assert_eq!(
        world.current_chapter(),
        None,
        "nothing is current before the boot"
    );

    // Main: Wait (event(Chapter001.Started)); Started1 = 1; Wait (event(Chapter001.Booted));
    // Booted1 = 1. Most campaign scripts open exactly like this.
    world.add_macro_instance(
        script,
        macro_main(vec![
            wait_event("Chapter001", "Started"),
            set_flag("Started1"),
            wait_event("Chapter001", "Booted"),
            set_flag("Booted1"),
        ]),
        "Main",
        [("Chapter001".to_string(), MacroValue::Entity(chapter(0)))].into(),
    );
    world.think_triggers(0.016, Vec3::new(1.0e6, 1.0e6, 1.0e6));
    world.think_triggers(0.016, Vec3::new(1.0e6, 1.0e6, 1.0e6));
    assert_eq!(world.current_chapter(), Some(chapter(0)));
    assert_eq!(
        world.macros().variable(0, "Started1"),
        Some(&MacroValue::Int(1)),
        "the level start raises the first chapter's Started"
    );
    assert_eq!(
        world.macros().variable(0, "Booted1"),
        Some(&MacroValue::Int(1)),
        "then its Booted"
    );
    assert_eq!(world.activated_level_exit(), None);
}

/// T09-210: a reset boots the level's copy again: its areas still report, its scripts start
/// from the top, and what one of them did since is undone and can be done again.
#[test]
fn a_reset_runs_the_areas_and_scripts_again() {
    use crate::macros::MacroValue;

    let mut records = chapter_chain_records(1, [10, 11, 12], 20);
    records.push(detector_record(
        30,
        [0.0, 0.0, 50.0],
        None,
        true,
        false,
        4.0,
    ));
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&records);
    let script = report.entities[4].1.unwrap();
    let area = report.entities[5].1.unwrap();
    world.add_macro_instance(
        script,
        macro_main(vec![wait_event("Area", "Activated"), set_flag("Seen")]),
        "Main",
        [("Area".to_string(), MacroValue::Entity(area))].into(),
    );
    let level = world.clone();
    let away = Vec3::new(1.0e6, 1.0e6, 1.0e6);
    let walk_in = |world: &mut GameplayWorld| {
        for _ in 0..3 {
            world.think_triggers(0.05, Vec3::new(0.0, 0.0, 50.0));
        }
        world.macros().variable(0, "Seen").cloned()
    };
    world.think_triggers(0.05, away);
    let mut save = world.chapter_save().expect("the first chapter is current");
    let before = world.macros().variable(0, "Seen").cloned();
    assert_eq!(walk_in(&mut world), Some(MacroValue::Int(1)));
    for _ in 0..2 {
        world.reset_to_chapter(&level, &mut save, true);
        world.think_triggers(0.05, away);
        assert_eq!(world.macros().variable(0, "Seen").cloned(), before);
        assert_eq!(walk_in(&mut world), Some(MacroValue::Int(1)));
    }
}

/// A placed item taken as a player takes it, for the reset tests.
fn take_item(world: &mut GameplayWorld, id: EntityId) {
    assert!(world.items.remove(&id).is_some(), "the item is there");
    world.picked_items.insert(id);
    let _ = world.model.destroy(id);
    world.model.flush_destroyed();
}

/// T09-210 (`chapter-restore.md` sections 3 and 3.3, `chapter-restore-players.md` section 3.3): a
/// reset to the second chapter boots the level again without what belongs to the first chapter,
/// the scripts hear the first chapter's `Finished` and the second's `Booted` again, a placed enemy
/// killed is back, the objectives are as the chapter began, and after a death the treasure taken
/// since the chapter began stays taken while one taken before is back.
#[test]
fn a_reset_to_a_chapter_boots_the_level_again_without_the_chapters_before() {
    use crate::macros::MacroValue;

    let linked =
        |r: Record, chapter: u32| r.member("SBaseEntity", "1", RecordValue::Ref(Some(chapter)));
    let mut records = chapter_chain_records(1, [10, 11, 12], 20);
    records.extend([
        Record::new(21, "CMacroEntity"),
        linked(puppet_record(30, 100, 100, 0, 0), 10),
        puppet_record(31, 100, 100, 0, 0),
        item_record(40, "STreasureItemSEntity", [5.0, 0.0, 0.0]),
        item_record(41, "STreasureItemMEntity", [6.0, 0.0, 0.0]),
        item_record(42, "SArmorItemMEntity", [7.0, 0.0, 0.0]),
        Record::new(50, "SMissionObjectiveEntity"),
    ]);
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&records);
    let id = |k: usize| report.entities[k].1.unwrap();
    let (second, first_script, second_script) = (id(2), id(4), id(5));
    let (early, enemy) = (id(6), id(7));
    let (before, since, armour, objective) = (id(8), id(9), id(10), id(11));
    world.add_macro_instance(
        first_script,
        macro_main(vec![
            wait_event("Chapter001", "Finished"),
            set_flag("Finished1"),
        ]),
        "Main",
        [("Chapter001".to_string(), MacroValue::Entity(id(1)))].into(),
    );
    world.add_macro_instance(
        second_script,
        macro_main(vec![
            wait_event("Chapter002", "Booted"),
            set_flag("Booted2"),
        ]),
        "Main",
        [("Chapter002".to_string(), MacroValue::Entity(second))].into(),
    );
    let level = world.clone();
    let away = Vec3::new(1.0e6, 1.0e6, 1.0e6);
    world.think_triggers(0.05, away);
    assert!(
        world.puppet(early).is_some(),
        "the first chapter's enemy is there"
    );
    take_item(&mut world, before);
    assert!(world.activate_chapter(second));
    world.think_triggers(0.05, away);
    assert_eq!(
        world.macros().variable(0, "Finished1"),
        Some(&MacroValue::Int(1))
    );
    assert_eq!(
        world.macros().variable(1, "Booted2"),
        None,
        "a start is not a boot"
    );
    let objective_then = world.objective(objective).unwrap();
    let mut save = world.chapter_save().unwrap();

    // Since the chapter began: the enemy dies, an objective is done, both items are taken.
    world
        .puppet_mut(enemy)
        .unwrap()
        .receive_damage(crate::projectile::DamageHit {
            impulse: None,
            amount: 1.0e9,
            damage_type: DamageType::Piercing,
            dealer: TargetId(0),
            direction: Vec3::ZERO,
            point: Vec3::ZERO,
        });
    let _ = world.sync_deaths();
    let _ = world.action_for_test(MacroValue::Entity(objective), "MarkDone", &[]);
    take_item(&mut world, since);
    take_item(&mut world, armour);
    assert_ne!(world.objective(objective).unwrap(), objective_then);

    world.reset_to_chapter(&level, &mut save, true);
    assert_eq!(world.current_chapter(), Some(second));
    assert!(world.puppet(enemy).is_some(), "the placed enemy is back");
    assert!(
        world.puppet(early).is_none(),
        "the first chapter's enemy is left out"
    );
    assert_eq!(world.objective(objective).unwrap(), objective_then);
    assert!(
        world.items.contains_key(&before),
        "taken before the chapter: back"
    );
    assert!(world.items.contains_key(&armour), "not treasure: back");
    assert!(
        !world.items.contains_key(&since),
        "treasure taken since: gone"
    );
    world.think_triggers(0.05, away);
    assert_eq!(
        world.macros().variable(0, "Finished1"),
        Some(&MacroValue::Int(1)),
        "the scripts hear the first chapter's Finished again"
    );
    assert_eq!(
        world.macros().variable(1, "Booted2"),
        Some(&MacroValue::Int(1)),
        "and the second chapter's Booted"
    );

    // A continue brings the treasure back, and the list stays for the next death.
    world.reset_to_chapter(&level, &mut save, false);
    assert!(world.items.contains_key(&since));
    world.reset_to_chapter(&level, &mut save, true);
    assert!(!world.items.contains_key(&since));
}

/// T09-242: a reset does not boot the doors of the chapters before, so they stay as they were left.
#[test]
fn a_reset_leaves_an_earlier_chapters_door_as_it_was() {
    let mut records = chapter_chain_records(1, [10, 11, 12], 20);
    let first = records.len();
    for (id, chapter) in [(60, 10), (61, 11)] {
        let door = door_record(id, [0.0, 0.0, -50.0], false, 1.0, false, "Open");
        records.push(in_chapter(door, chapter));
    }
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&records);
    let id = |k: usize| report.entities[k].1.unwrap();
    let (second, earlier, current) = (id(2), id(first), id(first + 1));
    let level = world.clone();
    let away = Vec3::new(1.0e6, 1.0e6, 1.0e6);
    world.think_triggers(0.05, away);
    assert!(world.activate_chapter(second));
    let mut save = world.chapter_save().unwrap();
    for door in [earlier, current] {
        let door = world.doors.get_mut(&door).unwrap();
        door.touch();
        door.tick(10.0);
        assert_eq!(door.state, DoorState::Open);
    }

    world.reset_to_chapter(&level, &mut save, true);
    assert_eq!(world.doors[&earlier].state, DoorState::Open);
    assert_eq!(world.doors[&current].state, DoorState::Closed);
    // Its wait to close by itself was dropped with every other pending think.
    let door = world.doors.get_mut(&earlier).unwrap();
    door.tick(10.0);
    assert_eq!(door.state, DoorState::Open);
}

/// T09-867: a prop in a joint of the level stays where it is, unless a script waits for it to be
/// taken: that script unties it (the arm in the bridge switch of `5_1`).
#[test]
fn a_tied_prop_is_taken_when_a_script_waits_for_it() {
    use ss2_sim::wld_macro::{MacroStatement, ObjExpr};

    use crate::macros::MacroValue;

    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[
        item_record(1, "SPropEntity", [0.0; 3])
            .member("SPropEntity", "200", RecordValue::File("arm.mdl".into()))
            .member(
                "SPropEntity",
                "en_ulCurrentObjectManipulationFlags",
                RecordValue::Int(2),
            ),
        item_record(2, "CTestJointEntity", [0.0; 3]).member(
            "CTestJointEntity",
            "3",
            RecordValue::Ref(Some(1)),
        ),
        Record::new(3, "CMacroEntity"),
    ]);
    let id = |k: usize| report.entities[k].1.unwrap();
    let mechanism = crate::prop_hulls::PropMechanism {
        hulls: vec![crate::prop_hulls::TemplateHull {
            kind: crate::prop_hulls::HullKind::Box {
                half: Vec3::splat(0.3),
            },
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            part: String::new(),
            body: true,
            hinged: false,
        }],
        mass: 10.0,
        ..Default::default()
    };
    let name = crate::prop_hulls::DEFAULT_MECHANISM;
    world
        .prop_mechanisms
        .insert(("arm.mdl".into(), name.into()), Ok(mechanism));
    let mut arm = world.props.remove(&id(0)).unwrap();
    world.fit_prop(&mut arm);
    world.props.insert(id(0), arm);
    let seen = |w: &GameplayWorld| w.takeable_prop(Vec3::Y * 2.0, Vec3::NEG_Y, 4.0);
    assert!(seen(&world).is_none(), "the joint holds it");

    world.add_macro_instance(
        id(2),
        macro_main(vec![
            wait_event("Arm", "BeenTaken"),
            MacroStatement::Action {
                object: ObjExpr::Var("Joint".into()),
                name: "Unlink".into(),
                args: vec![],
                is_async: false,
            },
        ]),
        "Main",
        [
            ("Arm".to_string(), MacroValue::Entity(id(0))),
            ("Joint".to_string(), MacroValue::Entity(id(1))),
        ]
        .into(),
    );
    let away = Vec3::splat(1.0e6);
    world.think_triggers(0.05, away);
    assert_eq!(seen(&world).map(|s| s.1), Some(id(0)));
    assert!(world.take_prop(id(0)));
    world.think_triggers(0.05, away);
    assert!(world.prop_joints.is_empty(), "the script untied it");
    assert_eq!(world.carried_prop(), Some(id(0)));
}

/// T09-867: what is taken is only hidden, so the secret and the objective placed as parts of it
/// can still be marked by a script afterwards (the trumpets of `2_1` and `2_2`, the shotgun of
/// `3_1`).
#[test]
fn what_hangs_on_a_taken_item_outlives_it() {
    let under = |r: Record| Record {
        parent: Some(1),
        ..r
    };
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[
        item_record(1, "CGenericItemEntity", [0.0; 3]),
        under(item_record(2, "CSecretEntity", [0.0; 3])),
        under(item_record(3, "SMissionObjectiveEntity", [0.0; 3])),
        item_record(4, "CGenericItemEntity", [0.0; 3]),
    ]);
    let id = |k: usize| report.entities[k].1.unwrap();
    let mut vitals = PlayerVitals::spawn(50.0, 0.0);
    let mut pickups = PlayerPickups::new();
    let taken = world.collect_pickups(&standing(0.0, 0.0), &mut vitals, &mut pickups, None);
    assert_eq!(taken.len(), 2);
    assert!(world.items.is_empty(), "both are out of the level");
    assert!(world.is_gone(id(3)), "nothing hung on the second");

    let undone = world.objective(id(2)).unwrap();
    let mark = |w: &mut GameplayWorld, k: usize, name: &str| {
        let _ = w.action_for_test(crate::macros::MacroValue::Entity(id(k)), name, &[]);
    };
    mark(&mut world, 1, "MarkFulfilled");
    mark(&mut world, 2, "MarkDone");
    assert_eq!(world.secrets_found(), 1);
    assert_ne!(world.objective(id(2)).unwrap(), undone);
}

/// T09-930: the copy a chapter restarts from is older than the players, but its scripts and first waves are for them.
#[test]
fn a_chapter_restarts_for_the_players_who_are_there() {
    use crate::entities::ResetKind;

    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&chapter_chain_records(1, [10, 11, 12], 20));
    let level = world.clone();
    world.set_start_chapter(report.entities[2].1.unwrap());
    world.set_single_player(false);
    world.set_enemy_multiplier(3);
    world.set_enemy_max_multiplier(150);
    world.boot_macros();
    let mut save = world.chapter_save().unwrap();
    for kind in [ResetKind::Death, ResetKind::Restart, ResetKind::Continue] {
        world.reset_to_chapter_as(&level, &mut save, kind);
        assert!(!world.is_single_player());
        assert_eq!(world.enemy_multipliers(), (3, 150));
    }
}

/// T09-241: a restart of the chapter gives the secrets back as the chapter began and the treasure with them;
/// a death leaves the secrets found.
#[test]
fn a_chapter_restart_gives_the_secrets_back() {
    use crate::entities::ResetKind;

    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&chapter_chain_records(1, [10, 11, 12], 20));
    let second = report.entities[2].1.unwrap();
    let level = world.clone();
    world.set_start_chapter(second);
    world.boot_macros();
    let mut save = world.chapter_save().unwrap();
    world.restore_secrets(&super::chapters::SecretSave {
        found: std::collections::BTreeMap::new(),
        count: 3,
    });

    world.reset_to_chapter_as(&level, &mut save, ResetKind::Death);
    assert_eq!(world.secrets_found(), 3, "a death leaves the secrets found");
    world.reset_to_chapter_as(&level, &mut save, ResetKind::Restart);
    assert_eq!(world.secrets_found(), 0, "a restart takes them back");
}

#[test]
fn chapter_start_finishes_the_chapters_passed_and_starts_the_target() {
    use ss2_sim::wld_macro::{MacroStatement, ObjExpr};

    use crate::macros::MacroValue;

    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&chapter_chain_records(1, [10, 11, 12], 20));
    let chapter = |k: usize| report.entities[1 + k].1.unwrap();
    let script = report.entities[4].1.unwrap();
    let start = |var: &str| MacroStatement::Action {
        object: ObjExpr::Var(var.into()),
        name: "Start".into(),
        args: vec![],
        is_async: false,
    };
    // Chapter003.Start() skips Chapter002: Chapter001 and Chapter002 get Finished, Chapter003
    // Started; starting the finished Chapter002 afterwards changes nothing (only a reset goes
    // back).
    world.add_macro_instance(
        script,
        macro_main(vec![
            wait_event("Chapter001", "Started"),
            start("Chapter003"),
            wait_event("Chapter002", "Finished"),
            set_flag("Finished2"),
            start("Chapter002"),
        ]),
        "Main",
        [
            ("Chapter001".to_string(), MacroValue::Entity(chapter(0))),
            ("Chapter002".to_string(), MacroValue::Entity(chapter(1))),
            ("Chapter003".to_string(), MacroValue::Entity(chapter(2))),
        ]
        .into(),
    );
    for _ in 0..4 {
        world.think_triggers(0.016, Vec3::new(1.0e6, 1.0e6, 1.0e6));
    }
    assert_eq!(
        world.macros().variable(0, "Finished2"),
        Some(&MacroValue::Int(1)),
        "a chapter passed on the way gets Finished"
    );
    assert_eq!(world.current_chapter(), Some(chapter(2)));
    assert_eq!(
        world.named_event_counts().get("Finished"),
        Some(&2),
        "Chapter001 and Chapter002"
    );
    assert_eq!(
        world.named_event_counts().get("Started"),
        Some(&2),
        "Chapter001 at the boot, Chapter003 by the script"
    );
    assert_eq!(
        world.activated_level_exit(),
        Some("Content/Levels/Next/Next.wld"),
        "the last chapter of the chain carries the level change"
    );
    assert!(
        world.macros().unsupported().is_empty(),
        "{:?}",
        world.macros().unsupported()
    );
}

#[test]
fn a_detector_area_that_targets_a_chapter_activates_it() {
    let mut world = GameplayWorld::new();
    let mut records = chapter_chain_records(1, [10, 11, 12], 20);
    records.push(detector_record(
        30,
        [50.0, 0.0, 0.0],
        Some(11),
        true,
        false,
        2.0,
    ));
    let report = world.spawn_records(&records);
    let chapter = |k: usize| report.entities[1 + k].1.unwrap();
    world.think_triggers(0.016, Vec3::new(1.0e6, 1.0e6, 1.0e6));
    assert_eq!(world.current_chapter(), Some(chapter(0)));
    world.think_triggers(0.016, Vec3::new(50.0, 0.0, 0.0));
    world.think_triggers(0.016, Vec3::new(50.0, 0.0, 0.0));
    assert_eq!(world.current_chapter(), Some(chapter(1)));
}

#[test]
fn a_spawner_with_no_placement_of_its_own_spawns_where_its_template_stands() {
    let mut world = GameplayWorld::new();
    // A retail spawner has no property record, so no placement: only the template has one
    // (`puppet_record` puts it at (1, 2, 3)).
    let mut spawner = spawner_record(
        100,
        [0.0, 0.0, 0.0],
        200,
        SpawnerSpec {
            ct_total: 1,
            ct_group: 1,
            delay_initial: 0.0,
            delay_single: 0.0,
            delay_group: 0.0,
            delay_death: 0.0,
            limit_type: 3,
        },
    );
    spawner.placement = None;
    let template = puppet_record(200, 100, 100, 0, 0);
    let report = world.spawn_records(&[spawner, template]);
    let spawner_id = report.entities[0].1.unwrap();
    let effective = Effective::new(
        DifficultyTable::PC.get(Difficulty::Normal),
        &CoopScaling::NONE,
        1,
    )
    .unwrap();
    assert!(world.trigger_spawner_simple(spawner_id, &effective));
    let spawned = world.think_spawners(0.1);
    assert_eq!(spawned.len(), 1);
    let at = world.puppet(spawned[0]).unwrap().position;
    assert!(
        (at - Vec3::new(1.0, 2.0, 3.0)).length() < 1e-4,
        "spawned at {at:?}, not at the template"
    );
}

// ---- macro entities started by a script (`CMacroEntity.4`, `StartFunction`, `Run` on an object)

/// `Action Var.name(args…)`.
fn action(
    var: &str,
    name: &str,
    args: Vec<ss2_sim::wld_macro::MacroVariant>,
) -> ss2_sim::wld_macro::MacroStatement {
    ss2_sim::wld_macro::MacroStatement::Action {
        object: ss2_sim::wld_macro::ObjExpr::Var(var.into()),
        name: name.into(),
        args,
        is_async: false,
    }
}

#[test]
fn a_macro_entity_that_does_not_start_itself_runs_only_when_a_script_starts_it() {
    use ss2_sim::wld_macro::MacroVariant;

    use crate::macros::MacroValue;

    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[
        // `.4` = 0: the boot leaves it idle (293 of the retail data's 1,094 macro entities).
        Record::new(300, "CMacroEntity").member("CMacroEntity", "4", RecordValue::Int(0)),
        Record::new(301, "CMacroEntity").member("CMacroEntity", "4", RecordValue::Int(1)),
    ]);
    let idle = report.entities[0].1.unwrap();
    let starter = report.entities[1].1.unwrap();
    world.add_macro_instance(idle, macro_main(vec![set_flag("Ran")]), "Main", [].into());
    world.add_macro_instance(
        starter,
        macro_main(vec![
            wait_event("Starter", "Go"),
            action(
                "Idle",
                "StartFunction",
                vec![MacroVariant::Str("Main".into())],
            ),
        ]),
        "Main",
        [
            ("Idle".to_string(), MacroValue::Entity(idle)),
            ("Starter".to_string(), MacroValue::Entity(starter)),
        ]
        .into(),
    );
    world.think_triggers(0.016, Vec3::new(1.0e6, 1.0e6, 1.0e6));
    assert_eq!(
        world.macros().variable(0, "Ran"),
        None,
        "the boot does not start a macro entity whose .4 is 0"
    );
    world.send_event_after(
        crate::triggers::GameEvent::Named {
            name: "Go".into(),
            object: Some(starter),
        },
        0.0,
    );
    world.think_triggers(0.016, Vec3::new(1.0e6, 1.0e6, 1.0e6));
    world.think_triggers(0.016, Vec3::new(1.0e6, 1.0e6, 1.0e6));
    assert_eq!(
        world.macros().variable(0, "Ran"),
        Some(&MacroValue::Int(1)),
        "StartFunction(\"Main\") starts it"
    );
    assert!(
        world.macros().unsupported().is_empty(),
        "{:?}",
        world.macros().unsupported()
    );
}

#[test]
fn start_function_with_an_object_and_run_on_a_puppet_set_this_to_that_object() {
    use ss2_sim::wld_macro::{
        MacroBlock, MacroFunction, MacroProgram, MacroStatement, MacroVariant, ObjExpr,
    };

    use crate::macros::MacroValue;

    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[
        Record::new(300, "CMacroEntity"),
        Record::new(301, "CMacroEntity").member("CMacroEntity", "4", RecordValue::Int(0)),
        puppet_record(200, 100, 100, 0, 0),
    ]);
    let script = report.entities[0].1.unwrap();
    let behaviour = report.entities[1].1.unwrap();
    let puppet = report.entities[2].1.unwrap();
    // The standard-behaviour macro: `Main` records its `This`. The level script hands it a
    // spawnee with `StartFunction("Main", Spawnee)`, and runs its own `Mark` on the spawnee with
    // `Run Spawnee.Mark` (the puppet is not a macro entity).
    let record_this = |var: &str| MacroStatement::Assign {
        var: var.into(),
        value: ObjExpr::This,
    };
    let block = |statements| MacroBlock { id: 0, statements };
    world.add_macro_instance(
        behaviour,
        macro_main(vec![record_this("Handled")]),
        "Main",
        [].into(),
    );
    world.add_macro_instance(
        script,
        std::sync::Arc::new(MacroProgram {
            functions: vec![
                MacroFunction {
                    name: "Main".into(),
                    class: String::new(),
                    body: block(vec![
                        action(
                            "Behaviour",
                            "StartFunction",
                            vec![
                                MacroVariant::Str("Main".into()),
                                MacroVariant::Var("Spawnee".into()),
                            ],
                        ),
                        MacroStatement::Run {
                            object: ObjExpr::Var("Spawnee".into()),
                            function: "Mark".into(),
                            is_async: false,
                        },
                    ]),
                    handlers: vec![],
                },
                MacroFunction {
                    name: "Mark".into(),
                    class: "CLeggedCharacterEntity".into(),
                    body: block(vec![record_this("Marked")]),
                    handlers: vec![],
                },
            ],
        }),
        "Main",
        [
            ("Behaviour".to_string(), MacroValue::Entity(behaviour)),
            ("Spawnee".to_string(), MacroValue::Entity(puppet)),
        ]
        .into(),
    );
    world.think_triggers(0.016, Vec3::new(1.0e6, 1.0e6, 1.0e6));
    world.think_triggers(0.016, Vec3::new(1.0e6, 1.0e6, 1.0e6));
    assert!(
        world.macros().unsupported().is_empty(),
        "{:?}",
        world.macros().unsupported()
    );
    // T09-265: both are threads of a level instance (`StartFunction`'s of the behaviour's, the
    // `Run`'s of the script's own); no instance is made for the puppet.
    assert_eq!(world.macros().instance_count(), 2);
    assert_eq!(
        world.macros().variable(0, "Handled"),
        Some(&MacroValue::Entity(puppet))
    );
    assert_eq!(
        world.macros().variable(1, "Marked"),
        Some(&MacroValue::Entity(puppet))
    );
}

/// T02-048: what a load reads of the enemies ahead is what resolving them would read, and is not read again.
#[test]
fn enemies_resolved_from_files_read_ahead_are_those_resolved_from_the_files() {
    use ss2_core::crew::Crew;
    use ss2_vfs::{DirEntry, MemoryVfs, ReadSeek, Stat, VfsPath};

    struct Reads(MemoryVfs, std::sync::Mutex<Vec<String>>);

    impl Vfs for Reads {
        fn stat(&self, path: &VfsPath) -> ss2_core::Result<Stat> {
            self.0.stat(path)
        }

        fn open(&self, path: &VfsPath) -> ss2_core::Result<Box<dyn ReadSeek>> {
            let kind = path.as_str().rsplit_once('.').map(|(_, kind)| kind);
            if matches!(kind, Some("ep" | "cb")) {
                self.1.lock().unwrap().push(path.as_str().to_owned());
            }
            self.0.open(path)
        }

        fn list(&self, dir: &VfsPath) -> ss2_core::Result<Vec<DirEntry>> {
            self.0.list(dir)
        }
    }

    let puppet = |serial: u32, kind: u32| {
        let file = |ending| RecordValue::File(format!("content/test/{kind}.{ending}"));
        puppet_record(serial, 100, 100, 0, 0)
            .member("SPuppetEntity", "en_pppPuppetParams", file("ep"))
            .member("SPuppetEntity", "en_pcbCharacterBehavior", file("cb"))
    };
    let records: Vec<_> = (0..12).map(|n| puppet(41 + n, n % 5)).collect();
    let mut world = GameplayWorld::new();
    world.spawn_records(&records);
    let vfs = Reads(MemoryVfs::new(), std::sync::Mutex::default());
    let profile = AiProfile::default();

    let mut alone = world.clone();
    let counts = alone.resolve_enemy_attacks(&vfs, &profile);
    assert_eq!(counts.fallback, 12);
    vfs.1.lock().unwrap().clear();
    let ahead = Crew::new(3).scope(|| {
        let files = world.enemy_files(&vfs);
        let read = std::mem::take(&mut *vfs.1.lock().unwrap());
        assert_eq!(read.len(), 10, "each file of the five kinds once: {read:?}");
        world.resolve_enemies_with(&vfs, &profile, files)
    });
    assert_eq!(*vfs.1.lock().unwrap(), [""; 0], "and none again");
    assert_eq!(ahead, counts);
    let bytes = |world: &GameplayWorld| rmp_serde::to_vec_named(world).unwrap();
    assert!(bytes(&world) == bytes(&alone));
}

/// T09-063: a puppet made after `resolve_enemy_attacks` ran (a spawner's copy goes through the
/// same `build_puppet_runtime`) gets what that call resolved for its files: an own nominal speed
/// from the same range, the same attack profile, and the same `.cb` brain in its default state.
#[test]
fn a_puppet_made_later_is_equipped_from_the_resolution_cache() {
    use crate::behavior::tests::sample_behavior;
    let record = puppet_record(41, 100, 100, 0, 0)
        .member(
            "SPuppetEntity",
            "en_pppPuppetParams",
            RecordValue::File("content/test/kleer.ep".into()),
        )
        .member(
            "SPuppetEntity",
            "en_pcbCharacterBehavior",
            RecordValue::File("content/test/kleer.cb".into()),
        )
        .member(
            "SPuppetEntity",
            "en_idDefaultState",
            RecordValue::Text("Shooter".into()),
        );
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(std::slice::from_ref(&record));
    let id = report.entities[0].1.unwrap();
    assert!(
        world.puppet(id).unwrap().attack.is_none(),
        "nothing resolved yet"
    );

    let brain = PuppetBrain {
        def: std::sync::Arc::new(
            crate::behavior::CompiledBehavior::compile(&sample_behavior()).unwrap(),
        ),
        attacks: crate::enemy_attacks::AttackTables::default(),
    };
    world.resolved_cache.insert(
        (
            "content/test/kleer.ep".to_string(),
            Some("content/test/kleer.cb".to_string()),
        ),
        ResolvedPuppet {
            kill_score: 0,
            sniper_multiplier: 1.0,
            enemy_size: 1,
            turn_rate: Some(1.5),
            gun_accel: Some((4.0, 5.0)),
            gun_limits: None,
            attack: EnemyAttackProfile {
                chase_speed: 0.0,
                melee: Some(MeleeAttack {
                    range: 3.0,
                    damage: 9.0,
                }),
                shoot: None,
                knockout: None,
            },
            keep_breath: None,
            speed_range: Some((2.0, 4.0)),
            brain: Some(brain),
            behavior_failed: false,
            motion: None,
            clips: None,
            death: None,
            corpse: Default::default(),
            hull: None,
            body: None,
            solids: Default::default(),
            mass: None,
            loadout: None,
        },
    );
    let mut copy = world.build_puppet_runtime(id);
    world.attach_behavior(&mut copy, &record);
    let attack = copy.attack.as_ref().expect("equipped");
    assert_eq!(attack.melee.map(|m| m.damage), Some(9.0));
    assert!(
        (2.0..=4.0).contains(&attack.chase_speed),
        "{}",
        attack.chase_speed
    );
    assert!(copy.brain.is_some());
    assert_eq!(copy.turn_rate, None, "it is no turret");
    let mut turret = world.build_puppet_runtime(id);
    turret.fixed_mount = true;
    world.attach_behavior(&mut turret, &record);
    assert_eq!(turret.turn_rate, Some(1.5));
    assert_eq!(turret.gun_accel, Some((4.0, 5.0)));
    assert_eq!(
        copy.blackboard.state, 1,
        "the placed record's own start state"
    );
}

// ---- the boot rule of a chapter that is not the first (`docs/re/chapter-restore.md` 3.3) --------

/// The record with its chapter link (`SBaseEntity.1`) pointing at the chapter record `chapter`.
fn in_chapter(record: Record, chapter: u32) -> Record {
    record.member("SBaseEntity", "1", RecordValue::Ref(Some(chapter)))
}

#[test]
fn a_level_started_at_a_later_chapter_leaves_the_earlier_chapters_entities_shut_down() {
    // Chapters 10 -> 11 -> 12; the level starts at chapter 11.
    let mut records = chapter_chain_records(1, [10, 11, 12], 20);
    records.push(in_chapter(puppet_record(30, 100, 100, 0, 0), 10)); // an earlier chapter's enemy
    records.push(in_chapter(puppet_record(31, 100, 100, 0, 0), 11)); // the booting chapter's
    records.push(in_chapter(puppet_record(32, 100, 100, 0, 0), 12)); // a later chapter's
    records.push(puppet_record(33, 100, 100, 0, 0)); // no chapter link at all
    records.push(in_chapter(
        item_record(40, "SHealthItemMEntity", [0.0; 3]),
        10,
    ));
    records.push(item_record(41, "SHealthItemMEntity", [0.0; 3]));
    records.push(in_chapter(
        detector_record(50, [2000.0, 0.0, 0.0], None, false, false, 5.0),
        10,
    ));
    records.push(in_chapter(
        detector_record(51, [2000.0, 0.0, 0.0], None, false, false, 5.0),
        11,
    ));
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&records);
    let entity = |id: u32| {
        report
            .entities
            .iter()
            .find(|(oid, _)| *oid == id)
            .and_then(|&(_, e)| e)
            .unwrap()
    };
    let chapter = |id: u32| entity(id);
    assert_eq!(world.puppet_count(), 4);
    assert!(world.set_start_chapter(chapter(11)));

    world.think_triggers(0.016, Vec3::new(1.0e6, 1.0e6, 1.0e6)); // boots the level
    assert_eq!(world.current_chapter(), Some(chapter(11)));
    assert!(
        world.puppet(entity(30)).is_none(),
        "an earlier chapter's enemy is not booted"
    );
    for id in [31, 32, 33] {
        assert!(world.puppet(entity(id)).is_some(), "puppet {id} boots");
    }
    assert_eq!(world.puppet_count(), 3);
    assert_eq!(world.item_count(), 1, "only the unlinked pickup is shown");
    assert!(world.alive_items().all(|i| i.entity == entity(41)));
    let area = |id: u32| {
        world
            .trigger_areas()
            .find(|(e, _)| *e == entity(id))
            .map(|(_, a)| a.clone())
            .unwrap()
    };
    assert!(area(50).activated, "the earlier chapter's detector is dead");
    assert!(
        !area(51).activated,
        "the booting chapter's detector is armed"
    );
    assert_eq!(world.chapter_shut_down_count(), 3);
}

#[test]
fn starting_at_the_first_chapter_shuts_nothing_down() {
    let mut records = chapter_chain_records(1, [10, 11, 12], 20);
    records.push(in_chapter(puppet_record(30, 100, 100, 0, 0), 10));
    records.push(in_chapter(puppet_record(31, 100, 100, 0, 0), 12));
    let mut world = GameplayWorld::new();
    world.spawn_records(&records);
    world.think_triggers(0.016, Vec3::new(1.0e6, 1.0e6, 1.0e6));
    assert_eq!(world.puppet_count(), 2);
    assert_eq!(world.chapter_shut_down_count(), 0);
}

// ---- fixed mounts and behaviourless puppets (`docs/re/brain-assignment.md` section 4) ----------

/// A placed turret: the same record as [`puppet_record`] with the turret class.
fn turret_record(id: u32, at: [f32; 3]) -> Record {
    let mut record = puppet_record(id, 200, 200, 0, 0);
    record.class = "STurretCharacterEntity".into();
    record.placement = Some(Transform::from_translation(at));
    record
}

/// The same record with the behaviour file link stored empty, as a ride (a turret nobody
/// scripted) is placed.
fn without_behavior(record: Record) -> Record {
    record.member(
        "SPuppetProperties",
        "ep_pcbCharacterBehavior",
        RecordValue::Ref(None),
    )
}

fn heading_of(world: &GameplayWorld, id: EntityId) -> f32 {
    let t = world.model().world_transform(id).unwrap();
    crate::turret::yaw_of(ss2_core::math::Quat::from_array(t.rotation))
}

#[test]
fn a_turret_turns_towards_its_foe_but_never_walks() {
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[turret_record(300, [0.0, 0.0, 0.0])]);
    let id = report.entities[0].1.unwrap();
    assert!(world.puppet(id).unwrap().fixed_mount);
    // A mover that would walk 8 units a second: the turret must ignore it.
    world.puppet_mut(id).unwrap().attack = Some(EnemyAttackProfile {
        chase_speed: 8.0,
        ..melee_and_shoot_profile()
    });
    let foe = [Vec3::new(-30.0, 0.0, 0.0)]; // towards -X: a heading of +90 degrees
    let start = world.puppet(id).unwrap().position;
    let mut seen_turning = false;
    for _ in 0..120 {
        world.think_ai(&physics, &foe, &profile, 1.0 / 60.0);
        let yaw = heading_of(&world, id);
        seen_turning |= yaw > 0.1 && yaw < std::f32::consts::FRAC_PI_2 - 0.1;
    }
    assert_eq!(world.puppet(id).unwrap().position, start, "it never walks");
    assert_eq!(
        world.model().world_transform(id).unwrap().translation,
        start.to_array()
    );
    assert!(seen_turning, "the gun swings at a limited rate");
    assert!(
        (heading_of(&world, id) - std::f32::consts::FRAC_PI_2).abs() < 1e-3,
        "and ends up facing the foe: {}",
        heading_of(&world, id)
    );
}

/// T09-225: a turret's own brain turns its gun with the record's acceleration (it starts slowly
/// and ends on the foe) and tilts it up to a foe above it.
#[test]
fn a_turret_s_gun_speeds_up_and_tilts_towards_a_foe_above() {
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let mut world = GameplayWorld::new();
    let id = world
        .spawn_records(&[turret_record(300, [0.0, 0.0, 0.0])])
        .entities[0]
        .1
        .unwrap();
    {
        let puppet = world.puppet_mut(id).unwrap();
        puppet.attack = Some(melee_and_shoot_profile());
        puppet.turn_rate = Some(std::f32::consts::PI);
        puppet.gun_accel = Some((400f32.to_radians(), 400f32.to_radians()));
    }
    // Towards -X and 10 m up: a heading of +90 degrees.
    let foe = [Vec3::new(-10.0, 10.0, 0.0)];
    let mut first = 0.0;
    for _ in 0..90 {
        world.think_ai(&physics, &foe, &profile, 1.0 / 60.0);
        first = heading_of(&world, id);
        if first > 0.0 {
            break;
        }
    }
    assert!(first > 0.0 && first < 0.01, "it starts slowly: {first}");
    for _ in 0..180 {
        world.think_ai(&physics, &foe, &profile, 1.0 / 60.0);
    }
    assert!((heading_of(&world, id) - std::f32::consts::FRAC_PI_2).abs() < 1e-3);
    let gun = world.puppet(id).unwrap().gun;
    assert!(
        gun.pitch > 0.3 && gun.pitch <= crate::turret::PITCH_RANGE.1 + 1e-5,
        "{gun:?}"
    );
    assert_eq!(gun.yaw_speed, 0.0, "it stopped on the foe");
    assert_eq!(world.gun_pitch(id), Some(gun.pitch));
}

#[test]
fn a_legged_puppet_still_walks_where_a_turret_does_not() {
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(301, 100, 100, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    assert!(!world.puppet(id).unwrap().fixed_mount);
    world.puppet_mut(id).unwrap().position = Vec3::ZERO;
    world.puppet_mut(id).unwrap().attack = Some(EnemyAttackProfile {
        chase_speed: 8.0,
        ..melee_and_shoot_profile()
    });
    let foe = [Vec3::new(-30.0, 0.0, 0.0)];
    for _ in 0..60 {
        world.think_ai(&physics, &foe, &profile, 1.0 / 60.0);
    }
    assert!(world.puppet(id).unwrap().position.x < -1.0);
}

#[test]
fn a_puppet_with_no_behavior_file_has_no_think_loop() {
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    // Right next to the player, with a melee profile: a puppet with a behaviour attacks at once.
    let foe = [Vec3::new(1.0, 0.0, 0.0)];
    for (record, expect_attack) in [
        (puppet_record(302, 100, 100, 0, 0), true),
        (without_behavior(puppet_record(303, 100, 100, 0, 0)), false),
        (without_behavior(turret_record(304, [0.0; 3])), false),
    ] {
        let mut world = GameplayWorld::new();
        let report = world.spawn_records(&[record]);
        let id = report.entities[0].1.unwrap();
        assert_eq!(world.puppet(id).unwrap().passive, !expect_attack);
        world.puppet_mut(id).unwrap().position = Vec3::ZERO;
        world.puppet_mut(id).unwrap().attack = Some(melee_and_shoot_profile());
        let mut attacks = 0;
        for _ in 0..120 {
            attacks += world.think_ai(&physics, &foe, &profile, 1.0 / 60.0).len();
        }
        assert_eq!(attacks > 0, expect_attack);
        assert_eq!(
            world.puppet(id).unwrap().position,
            Vec3::ZERO,
            "a passive puppet stays where it is placed"
        );
        // Whatever its brain does, it is still a target that can die.
        assert!(world.puppet(id).unwrap().alive);
    }
}

#[test]
fn a_spawner_copy_of_a_behaviorless_puppet_is_passive_too() {
    let template = without_behavior(puppet_record(305, 100, 100, 0, 0));
    assert!(has_no_behavior(&template));
    assert!(!has_no_behavior(&puppet_record(306, 100, 100, 0, 0)));
    let linked = puppet_record(307, 100, 100, 0, 0).member(
        "SPuppetProperties",
        "ep_pcbCharacterBehavior",
        RecordValue::File("Content/SeriousSam2/Databases/Behaviors/Enemies/Lizard.cb".into()),
    );
    assert!(!has_no_behavior(&linked));
}

// ---- T09-087: the damage that decides whether a death explodes --------------------------------

fn puppet_with_death(threshold: i32, ignore_bullets: bool) -> (GameplayWorld, EntityId) {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(1, 1000, 1000, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    let p = world.puppet_mut(id).unwrap();
    p.health = 1000.0;
    p.max_health = 1000.0;
    p.death = Some(crate::enemy_attacks::DeathExplosion {
        threshold,
        ignore_bullets,
        damage: 30.0,
        falloff: 6.0,
        hotspot: 2.5,
        impulse: 0.0,
        up_ratio: 0.0,
    });
    (world, id)
}

fn hit_of(world: &mut GameplayWorld, id: EntityId, amount: f32, damage_type: DamageType) {
    use crate::projectile::{DamageHit, DamageTarget, TargetId};
    world.puppet_mut(id).unwrap().receive_damage(DamageHit {
        impulse: None,
        amount,
        damage_type,
        dealer: TargetId(0),
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    });
}

#[test]
fn the_original_amounts_add_up_and_a_death_explodes_only_past_the_threshold() {
    let (mut world, id) = puppet_with_death(100, false);
    hit_of(&mut world, id, 60.0, DamageType::Explosion);
    hit_of(&mut world, id, 30.0, DamageType::Impact);
    assert_eq!(world.puppet(id).unwrap().accumulated_damage, 90);
    // Dies below the threshold: no explosion.
    world.puppet_mut(id).unwrap().set_alive(false);
    assert!(world.take_death_explosions().is_empty());
    // A fresh one that reaches it.
    let (mut world, id) = puppet_with_death(100, false);
    hit_of(&mut world, id, 60.0, DamageType::Explosion);
    hit_of(&mut world, id, 60.0, DamageType::Impact);
    world.puppet_mut(id).unwrap().set_alive(false);
    let blasts = world.take_death_explosions();
    assert_eq!(blasts.len(), 1);
    assert_eq!(blasts[0].entity, id);
    assert!(world.take_death_explosions().is_empty(), "each death once");
}

#[test]
fn a_kill_amount_counts_as_a_million_and_bullets_may_not_count_at_all() {
    let (mut world, id) = puppet_with_death(5000, false);
    hit_of(&mut world, id, i32::MAX as f32, DamageType::Unset);
    // It died of the kill amount: far past a threshold of 5000.
    assert_eq!(world.take_death_explosions().len(), 1);
    let (mut world, id) = puppet_with_death(50, true);
    hit_of(&mut world, id, 200.0, DamageType::Bullet);
    hit_of(&mut world, id, 200.0, DamageType::Slug);
    assert_eq!(world.puppet(id).unwrap().accumulated_damage, 0);
    hit_of(&mut world, id, 20.0, DamageType::Cut);
    assert_eq!(world.puppet(id).unwrap().accumulated_damage, 20);
    // A heal is not damage.
    hit_of(&mut world, id, -30.0, DamageType::Unset);
    assert_eq!(world.puppet(id).unwrap().accumulated_damage, 20);
}

/// The double shotgun's shot: up to 14 pellets of 12 points at a soldier of 19 health that bursts
/// at 100 (`SciFi_Grunt.ep`). It dies of the second pellet, and the rest of the shot still counts.
#[test]
fn all_the_pellets_of_the_shot_that_kills_count_towards_tearing_it_apart() {
    for (pellets, bursts) in [(8, 0), (9, 1), (14, 1)] {
        let (mut world, id) = puppet_with_death(100, false);
        let mut pellet = punch_hit(12.0 * crate::prop_push::BLAST_IMPULSE_PER_DAMAGE);
        pellet.damage_type = DamageType::Slug;
        let soldier = world.puppets.get_mut(&id).unwrap();
        soldier.health = 19.0;
        for _ in 0..pellets {
            soldier.receive_damage(pellet);
        }
        assert!(!soldier.alive);
        assert_eq!(world.take_death_explosions().len(), bursts, "{pellets}");
    }
}

#[test]
fn a_shot_does_not_move_a_living_puppet() {
    let (mut world, id) = puppet_with_death(100, false);
    let mut hit = punch_hit(1000.0);
    hit.damage_type = DamageType::Slug;
    let p = world.puppet_mut(id).unwrap();
    p.receive_damage(hit);
    assert!(p.alive);
    assert_eq!(p.death_motion.shove_step(0.1, None, false), Vec3::ZERO);
}

#[test]
fn a_death_noticed_by_sync_deaths_is_not_lost() {
    let (mut world, id) = puppet_with_death(0, false);
    world.puppet_mut(id).unwrap().set_alive(false);
    world.sync_deaths();
    assert_eq!(
        world.take_death_explosions().len(),
        1,
        "kept for the session"
    );
}

// ---- the world's music (T06-005) ------------------------------------------------------------------------------------------------------

fn world_info_record(id: u32) -> Record {
    Record::new(id, "CWorldInfoEntity")
        .member(
            "CWorldInfoProperties",
            "ep_pbsRelaxingMusic",
            RecordValue::File("music/relax.ogg".into()),
        )
        .member(
            "CWorldInfoProperties",
            "ep_fRelaxingMusicVol",
            RecordValue::Float(0.75),
        )
        .member(
            "CWorldInfoProperties",
            "ep_pbsFightMusic",
            RecordValue::File("music/fight.ogg".into()),
        )
        .member(
            "CWorldInfoProperties",
            "ep_pbsWarMusic",
            RecordValue::Ref(None),
        )
        .member(
            "CWorldInfoProperties",
            "ep_fContinuePlayAfterFight",
            RecordValue::Float(3.0),
        )
}

/// The world-info record's air-control numbers reach the walker's input (T07-090): negative or
/// absent is no override; and the level's numbers are taken again after a state is loaded over it.
#[test]
fn the_world_info_s_air_control_override_is_read() {
    use ss2_physics::controller::AirControlOverride;

    let read = |record: Record| {
        let mut world = GameplayWorld::new();
        let records = [record];
        let report = world.spawn_records(&records);
        world.collect_music(&records, &report);
        world
    };
    let set = |time: f32, factor: f32| {
        world_info_record(1)
            .member(
                "CWorldInfoProperties",
                "ep_fAirControlTimeOverride",
                RecordValue::Float(f64::from(time)),
            )
            .member(
                "CWorldInfoProperties",
                "ep_fAirControlFactorOverride",
                RecordValue::Float(f64::from(factor)),
            )
    };
    // The campaign's own: both -1, and a record without the members at all.
    assert_eq!(
        read(set(-1.0, -1.0)).air_control_override(),
        AirControlOverride::default()
    );
    assert_eq!(
        read(world_info_record(1)).air_control_override(),
        AirControlOverride::default()
    );
    // A deathmatch map's: a period of 1000 s and a factor of 2.
    let towers = read(set(1000.0, 2.0));
    assert_eq!(
        towers.air_control_override(),
        AirControlOverride {
            period: Some(1000.0),
            factor: Some(2.0)
        }
    );
    // A copy that took its state from a save (which does not hold it) takes the level's again.
    let mut loaded = GameplayWorld::new();
    assert_eq!(loaded.air_control_override(), AirControlOverride::default());
    loaded.adopt_level_data(&towers);
    assert_eq!(loaded.air_control_override(), towers.air_control_override());
}

/// An evil puppet that has a foe turns the music into a fight, and it relaxes three seconds after the foe is gone (the foe is forgotten
/// after 60 s unseen): the music state machine through the real AI step.
#[test]
fn an_evil_puppet_with_a_foe_makes_the_music_a_fight() {
    use crate::music::MusicType;

    let open = QueryWorld::new();
    let profile = AiProfile::default();
    let mut world = GameplayWorld::new();
    let records = [world_info_record(1), puppet_record(210, 100, 100, 0, 0)];
    let report = world.spawn_records(&records);
    world.collect_music(&records, &report);
    let id = report.entities[1].1.unwrap();
    world.puppet_mut(id).unwrap().position = Vec3::new(0.0, 0.0, 0.0);
    world.boot_music();
    assert_eq!(world.music().current(), Some(MusicType::Relaxing));
    assert_eq!(
        world.music_view().slots[0].sound.as_deref(),
        Some("music/relax.ogg")
    );
    assert!((world.music().slot_volume(MusicType::Relaxing) - 0.75).abs() < 1e-6);

    // Nobody in sight: calm.
    for _ in 0..180 {
        world.think_ai(&open, &[], &profile, 1.0 / 60.0);
        world.step_music(1.0 / 60.0);
    }
    assert!(!world.puppet_with_foe_exists());
    assert_eq!(world.music().current(), Some(MusicType::Relaxing));
    assert!(
        (world.music_view().slots[0].gain - 0.75).abs() < 1e-4,
        "faded in to its own volume"
    );

    // The player comes into sight: the puppet has a foe and the music is the fight, in the very step.
    let target = [Vec3::new(0.0, 0.0, -20.0)];
    world.wait_out_reaction_delay(&open, &target, &profile);
    world.think_ai(&open, &target, &profile, 1.0 / 60.0);
    world.step_music(1.0 / 60.0);
    assert!(world.puppet_with_foe_exists());
    assert_eq!(world.music().current(), Some(MusicType::Fight));
    assert_eq!(
        world.music_view().slots[2].sound.as_deref(),
        Some("music/fight.ogg")
    );

    // A puppet of the good side does not count, nor one without a behaviour: only evil ones with a foe.
    world.puppet_mut(id).unwrap().alignment = Alignment::Good;
    assert!(!world.puppet_with_foe_exists());
    world.puppet_mut(id).unwrap().alignment = Alignment::Evil;
    world.puppet_mut(id).unwrap().health = 9_000.0;
    assert!(
        !world.puppet_with_foe_exists(),
        "8,000 health and more is not an enemy"
    );
}

/// T06-069: a script that forces a track in its first line (the last level's, the arenas') is what the level plays: the start of
/// a chapter puts the music back to `Relaxing` before the scripts run, not after.
#[test]
fn the_music_a_script_starts_with_is_heard() {
    use crate::macros::MacroValue;
    use crate::music::MusicType;
    use ss2_sim::wld_macro::{
        MacroBlock, MacroFunction, MacroProgram, MacroStatement, MacroVariant, ObjExpr,
    };

    let mut world = GameplayWorld::new();
    let records = [world_info_record(1)];
    let report = world.spawn_records(&records);
    world.collect_music(&records, &report);
    let info = report.entities[0].1.unwrap();
    let action = |name: &str, args: &[&str]| MacroStatement::Action {
        object: ObjExpr::Var("WorldInfo".into()),
        name: name.into(),
        args: args
            .iter()
            .map(|a| MacroVariant::Str((*a).into()))
            .collect(),
        is_async: false,
    };
    let statements = vec![
        action("SetMusic", &["Continuous", "music/last.ogg"]),
        action("ForceMusic", &["Continuous"]),
    ];
    let program = MacroProgram {
        functions: vec![MacroFunction {
            name: "Main".into(),
            class: String::new(),
            body: MacroBlock { id: 0, statements },
            handlers: vec![],
        }],
    };
    let vars = std::iter::once(("WorldInfo".to_owned(), MacroValue::Entity(info))).collect();
    world.add_macro_instance(info, std::sync::Arc::new(program), "Main", vars);
    world.boot_macros();
    assert_eq!(world.music().current(), Some(MusicType::Continuous));
    let track = &world.music_view().slots[MusicType::Continuous.index()];
    assert_eq!(track.sound.as_deref(), Some("music/last.ogg"));
}

/// The three script actions go to the world-info entity only, with the original's argument rules.
#[test]
fn the_music_script_actions_go_to_the_world_info_entity() {
    use crate::macros::MacroValue;
    use crate::music::MusicType;

    let mut world = GameplayWorld::new();
    let records = [world_info_record(1), puppet_record(210, 100, 100, 0, 0)];
    let report = world.spawn_records(&records);
    world.collect_music(&records, &report);
    let info = report.entities[0].1.unwrap();
    let puppet = report.entities[1].1.unwrap();
    world.boot_music();
    let s = |v: &str| MacroValue::Str(v.to_owned());
    // Not the world-info entity: not ours.
    assert!(
        world
            .music_action(&[puppet], "ForceMusic", &[s("Tense")])
            .is_none()
    );
    // The world-info entity: refused names are not ours either.
    assert!(world.music_action(&[info], "Start", &[]).is_none());
    assert!(
        world
            .music_action(&[info], "SetMusic", &[s("Event"), s("music/jingle.ogg")])
            .is_some()
    );
    assert_eq!(
        world.music().slot_sound(MusicType::Event),
        Some("music/jingle.ogg")
    );
    assert!(
        world
            .music_action(&[info], "ForceMusic", &[s("Event")])
            .is_some()
    );
    assert_eq!(world.music().current(), Some(MusicType::Event));
    assert_eq!(
        world.music_view().slots[4].sound.as_deref(),
        Some("music/jingle.ogg")
    );
    // A given but unset sound variable does nothing at all.
    assert!(
        world
            .music_action(&[info], "ForceMusic", &[s("Fight"), MacroValue::Null])
            .is_some()
    );
    assert_eq!(world.music().current(), Some(MusicType::Event));
    assert!(
        world
            .music_action(&[info], "SetMusicVolume", &[s("Event"), MacroValue::Int(1)])
            .is_some()
    );
    assert!((world.music().slot_volume(MusicType::Event) - 1.0).abs() < 1e-6);
    world.music_track_finished(MusicType::Event);
    world.step_music(0.05);
    assert_eq!(world.music().current(), Some(MusicType::Relaxing));
}

/// The list an ammunition pack's record holds, as the world reader gives it.
#[test]
fn an_ammo_pack_s_quantities_come_from_its_record() {
    let entry = |index, quantity| {
        RecordValue::Struct(vec![
            RecordMember::new("CAmmoItem", "ai_aiAmmoIndex", RecordValue::Int(index)),
            RecordMember::new("CAmmoItem", "ai_slQuantity", RecordValue::Int(quantity)),
        ])
    };
    let list = RecordValue::Struct(vec![RecordMember::new(
        "CAmmoItemContainer",
        "1",
        RecordValue::List(vec![entry(1, 300), entry(9, 100)]),
    )]);
    let record = Record::new(1, "SAmmoPackItemEntity").member(
        "SAmmoPackItemEntity",
        "en_hcaiPackAmmo",
        list,
    );
    let amounts = pack_amounts(&record);
    assert_eq!((amounts[1], amounts[9]), (300, 100));
    assert_eq!(amounts.iter().sum::<u32>(), 400);
}

/// T09-190: a puppet that bursts apart leaves no body; one that does not falls, then sinks into
/// the floor before its corpse is gone.
#[test]
fn an_exploded_puppet_leaves_no_body_and_a_whole_one_sinks_before_it_is_gone() {
    let (mut world, id) = puppet_with_death(0, false);
    hit_of(&mut world, id, 5000.0, DamageType::from_raw(11));
    world.sync_deaths();
    assert_eq!(world.corpses().count(), 0);

    let (mut world, id) = puppet_with_death(100_000, false);
    hit_of(&mut world, id, 5000.0, DamageType::from_raw(11));
    world.sync_deaths();
    let corpse = world.corpses().next().expect("a body");
    let lying = corpse.world_from_model().w_axis.y;
    assert_eq!(corpse.age(), 0.0);
    world.tick_corpses(CORPSE_CLEANUP_SECONDS - 0.1);
    let corpse = world.corpses().next().expect("still there");
    assert!(corpse.world_from_model().w_axis.y < lying);
    // The disappear effect starts once, as the sinking does.
    assert_eq!(world.take_corpse_sinks().len(), 1);
    world.tick_corpses(0.05);
    assert!(world.take_corpse_sinks().is_empty());
}

/// T09-829: what flies from a puppet that explodes on the move takes its velocity.
#[test]
fn an_exploding_death_remembers_how_fast_the_puppet_moved() {
    let (mut world, id) = puppet_with_death(0, false);
    let velocity = Vec3::new(4.0, 0.0, 1.0);
    world.puppet_mut(id).unwrap().velocity = velocity;
    hit_of(&mut world, id, 5000.0, DamageType::from_raw(11));
    world.sync_deaths();
    assert_eq!(world.death_velocity(id), velocity);
}

/// T09-303: a body that did not burst as it died bursts when a hit takes the damage it has taken
/// to the threshold; a hit short of it, or a bullet where bullets do not count, leaves it.
#[test]
fn a_hit_on_a_corpse_bursts_it_when_the_damage_reaches_the_threshold() {
    let (mut world, id) = puppet_with_death(200, true);
    world.puppet_mut(id).unwrap().health = 10.0;
    hit_of(&mut world, id, 150.0, DamageType::from_raw(11));
    world.sync_deaths();
    assert_eq!(world.corpses().count(), 1, "under the threshold: a body");
    assert!(world.take_death_explosions().is_empty());
    assert_eq!(world.colliders().len(), 1, "shots can hit it");
    let hit = |amount: f32, damage_type: DamageType| crate::projectile::DamageHit {
        impulse: None,
        amount,
        damage_type,
        dealer: crate::projectile::TargetId(0),
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    };
    let mut targets = world.damage_targets_mut();
    assert_eq!(targets.len(), 1);
    // Bullets do not count for this one; a small blow is under the threshold.
    assert!(!targets[0].receive_damage(hit(500.0, DamageType::Bullet)));
    assert!(!targets[0].receive_damage(hit(20.0, DamageType::Impact)));
    drop(targets);
    assert_eq!(world.corpses().count(), 1);
    assert!(world.take_death_explosions().is_empty());
    world.damage_targets_mut()[0].receive_damage(hit(40.0, DamageType::Impact));
    let blasts = world.take_death_explosions();
    assert_eq!(blasts.len(), 1, "the hit that reached 200 bursts it");
    assert_eq!(blasts[0].entity, id);
    assert_eq!(world.corpses().count(), 0, "and the body is gone");
    assert!(world.colliders().is_empty());
    assert!(world.take_death_explosions().is_empty(), "once");
}

/// T09-829: the pieces of a body that a later hit bursts take the speed it has then.
#[test]
fn a_corpse_that_bursts_as_it_moves_gives_its_speed_to_the_pieces() {
    let (mut world, id) = puppet_with_death(200, true);
    world.puppet_mut(id).unwrap().health = 10.0;
    hit_of(&mut world, id, 150.0, DamageType::from_raw(11));
    world.sync_deaths();
    world.corpses[0].fall = Some(corpse_fall::CorpseFall::flying(Vec3::new(6.0, 0.0, 0.0)));
    world.damage_targets_mut()[0].receive_damage(crate::projectile::DamageHit {
        impulse: None,
        amount: 300.0,
        damage_type: DamageType::Impact,
        dealer: crate::projectile::TargetId(0),
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    });
    assert_eq!(world.take_death_explosions().len(), 1);
    assert_eq!(world.death_velocity(id), Vec3::new(6.0, 0.0, 0.0));
}

/// T09-567: a body that can still burst is still hit and still bursts after a quick save and a
/// load, with the damage it had already taken counted.
#[test]
fn a_corpse_that_can_burst_still_bursts_after_a_load() {
    let (mut world, id) = puppet_with_death(200, true);
    world.puppet_mut(id).unwrap().health = 10.0;
    hit_of(&mut world, id, 150.0, DamageType::from_raw(11));
    world.sync_deaths();
    assert_eq!(world.colliders().len(), 1, "shots can hit it");

    let bytes = rmp_serde::to_vec_named(&world).expect("encodes");
    let mut loaded: GameplayWorld = rmp_serde::from_slice(&bytes).expect("decodes");
    loaded.adopt_level_data(&world);
    assert_eq!(loaded.corpses().count(), 1);
    assert_eq!(loaded.colliders().len(), 1, "shots can still hit it");
    let hit = |amount: f32| crate::projectile::DamageHit {
        impulse: None,
        amount,
        damage_type: DamageType::Impact,
        dealer: crate::projectile::TargetId(0),
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    };
    assert!(!loaded.damage_targets_mut()[0].receive_damage(hit(20.0)));
    assert!(loaded.take_death_explosions().is_empty());
    loaded.damage_targets_mut()[0].receive_damage(hit(40.0));
    assert_eq!(
        loaded.take_death_explosions().len(),
        1,
        "the 150 taken before the save and the 60 after reach 200"
    );
    assert_eq!(loaded.corpses().count(), 0);
}

/// T09-875: how fast a puppet was moving, which a shooter leads it by, and the foe it was told to
/// take at once, come back from a save, not as rest and as nothing.
#[test]
fn a_puppets_speed_and_pending_retarget_come_back_from_a_save() {
    let (mut world, id) = puppet_with_death(200, true);
    {
        let puppet = world.puppet_mut(id).unwrap();
        puppet.velocity = Vec3::new(3.0, 0.0, -2.0);
        puppet.foes.retarget = true;
    }
    let bytes = rmp_serde::to_vec_named(&world).expect("encodes");
    let loaded: GameplayWorld = rmp_serde::from_slice(&bytes).expect("decodes");
    let puppet = loaded.puppet(id).unwrap();
    assert_eq!(puppet.velocity, Vec3::new(3.0, 0.0, -2.0));
    assert!(puppet.foes.retarget);
}

/// T09-190: only the hits of one burst count towards bursting apart: a puppet worn down by single
/// shots far enough apart falls whole.
#[test]
fn damage_is_forgotten_a_quarter_second_after_the_last_hit() {
    let (mut world, id) = puppet_with_death(100, false);
    let kind = DamageType::from_raw(11);
    for _ in 0..3 {
        hit_of(&mut world, id, 60.0, kind);
        for _ in 0..40 {
            world.puppet_mut(id).unwrap().forget_damage(1.0 / 144.0);
        }
    }
    assert_eq!(world.puppet(id).unwrap().accumulated_damage, 0);
    hit_of(&mut world, id, 60.0, kind);
    world.puppet_mut(id).unwrap().forget_damage(0.2);
    hit_of(&mut world, id, 60.0, kind);
    assert_eq!(world.puppet(id).unwrap().accumulated_damage, 120);
}

#[test]
fn a_bigger_puppet_plays_its_run_slower() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(7, 150, 200, 40, 50)]);
    let id = report.entities[0].1.unwrap();
    let puppet = world.puppets.get_mut(&id).unwrap();
    puppet.params_path = Some("p.ep".into());
    puppet.stretch = 1.5;
    puppet.body = Some(crate::puppet_body::PuppetBody {
        health_bar: Default::default(),
        stretch: 2.0,
        view_origin: Vec3::Y,
        view_sitting: None,
        pose_heights: None,
        shoot_target: Vec3::Y,
        forces_piercing_to_explode: false,
        piercing_resilience: 1.0,
        bones_move_hulls: false,
        look: None,
        max_health: None,
        healing: None,
        kick: None,
    });
    let run = crate::model_clips::ModelClips::with_clips([("Run".to_string(), 1.0)])
        .with_moving_schemes(vec![ss2_format_mat::MovingAnimationScheme {
            animations: vec![ss2_format_mat::MovingAnimation {
                animation: "Run".into(),
                term: false,
                nominal: 6.0,
                reverse: false,
                pose: moving_anim::pose::STAND,
                direction: ss2_format_mat::MOVING_ANY,
                speed: ss2_format_mat::MOVING_ANY,
                tools: Vec::new(),
                readiness: ss2_format_mat::MOVING_ANY,
                shield: -1,
                emotion: ss2_format_mat::MOVING_ANY,
                no_body: false,
            }],
            bodies: Vec::new(),
            transitions: Vec::new(),
            base: ss2_format_mat::SchemeRef::None,
        }]);
    let clips = BTreeMap::from([("p.ep".to_string(), (Arc::new(run), 0.0))]);
    let movement = Movement {
        speed: 6.0,
        relative: 0.0,
        turn_rate: 0.0,
    };
    animate_movement(puppet, &clips, movement, 0.1);
    // The clip's own speed, over a body three times the model's size.
    let rate = puppet.locomotion.playing().unwrap().rate;
    assert!((rate - 1.0 / 3.0).abs() < 1e-4, "{rate}");
}

/// T09-235 (found in `1_8_bossarena`): the boss's hull, taken from its model, is 130 m wide in
/// radius; the characters around it were pushed out of it a metre a tick, and the catapults'
/// crews 77 m off its last stand shook between their place and the push. Nothing is kept out of
/// a boss, as nothing stops a boss.
#[test]
fn nobody_is_pushed_out_of_a_bosss_model_wide_hull() {
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[
        puppet_record(1, 100, 100, 0, 0),
        puppet_record(2, 100, 100, 0, 0),
    ]);
    let (boss, near) = (report.entities[0].1.unwrap(), report.entities[1].1.unwrap());
    {
        let boss = world.puppet_mut(boss).unwrap();
        boss.script.boss = true;
        boss.position = Vec3::ZERO;
        boss.hull.radius = 20.0;
    }
    world.puppet_mut(near).unwrap().position = Vec3::new(10.0, 0.0, 0.0);
    for _ in 0..30 {
        world.think_ai(&physics, &[], &profile, 1.0 / 60.0);
    }
    let at = world.puppet(near).unwrap().position;
    assert!(
        (at.x - 10.0).abs() < 1e-3 && at.z.abs() < 1e-3,
        "pushed to {at}"
    );
}

/// T09-262: the hull is measured at the size the boss is placed at; Kleerofski's 3 m capsule
/// collides as a character's does, the Transformer's 8.3 m does not (stand-in).
#[test]
fn only_a_wide_boss_hull_walks_free() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(1, 100, 100, 0, 0)]);
    let puppet = world.puppet_mut(report.entities[0].1.unwrap()).unwrap();
    puppet.script.boss = true;
    puppet.hull.radius = 3.0;
    assert!(!puppet.walks_free());
    puppet.hull.radius = 8.3;
    assert!(puppet.walks_free());
    // T09-771: no closing door moves it (it would be put metres away, out of the scenery).
    assert!(!puppet.can_be_wedged());
    puppet.script.boss = false;
    assert!(!puppet.walks_free());
}

/// T09-873: the Pyramid stands in `7_7_mental` from its first chapter, long before its script registers it as the boss:
/// a hull that wide is out of the crowd all the same, and nobody within its 252 m is pushed out or stopped.
#[test]
fn a_huge_hull_walks_free_before_it_is_registered() {
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[
        puppet_record(1, 100, 100, 0, 0),
        puppet_record(2, 100, 100, 0, 0),
    ]);
    let (huge, near) = (report.entities[0].1.unwrap(), report.entities[1].1.unwrap());
    {
        let huge = world.puppet_mut(huge).unwrap();
        assert!(!huge.script.boss);
        huge.position = Vec3::ZERO;
        huge.hull.radius = 252.0;
        assert!(huge.walks_free());
        huge.hull.radius = 20.0;
        assert!(
            !huge.walks_free(),
            "an ordinary hull of 20 m that is no boss is a body of the crowd"
        );
        huge.hull.radius = 252.0;
    }
    world.puppet_mut(near).unwrap().position = Vec3::new(10.0, 0.0, 0.0);
    for _ in 0..30 {
        world.think_ai(&physics, &[], &profile, 1.0 / 60.0);
    }
    let at = world.puppet(near).unwrap().position;
    assert!(
        (at.x - 10.0).abs() < 1e-3 && at.z.abs() < 1e-3,
        "pushed to {at}"
    );
}

/// T09-309: a corpse sinks with the timing of its puppet's own configuration, and its disappear
/// effect has the size the file sets.
#[test]
fn a_corpse_keeps_the_timing_and_effect_size_of_its_puppets_file() {
    let (mut world, id) = puppet_with_death(100_000, false);
    world.puppet_mut(id).unwrap().corpse = crate::enemy_attacks::CorpseConfig {
        effect_size: Some(3.5),
        own_config: false,
        steady: Some(2.0),
        delay: Some(0.5),
        period: Some(1.0),
    };
    hit_of(&mut world, id, 5000.0, DamageType::from_raw(11));
    world.sync_deaths();
    let total = world.corpses().next().expect("a body").remaining();
    // The fall's clip, then 2.0 steady, 0.5 delay and 1.0 of sinking.
    assert!((3.5..8.5).contains(&total));
    let fall = total - 3.5;
    // Just before the disappear effect: nothing; then it plays once with the file's size.
    world.tick_corpses(fall + 1.9);
    assert!(world.take_corpse_sinks().is_empty());
    world.tick_corpses(0.2);
    let sinks = world.take_corpse_sinks();
    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].size, 3.5);
    // The body is gone only after the whole period.
    world.tick_corpses(1.3);
    assert_eq!(world.corpses().count(), 1);
    world.tick_corpses(0.5);
    assert_eq!(world.corpses().count(), 0);
}

/// T09-309: a puppet with a configuration of its own, as the one data file has, plays no disappear
/// effect.
#[test]
fn a_corpse_with_a_configuration_of_its_own_plays_no_disappear_effect() {
    let (mut world, id) = puppet_with_death(100_000, false);
    world.puppet_mut(id).unwrap().corpse = crate::enemy_attacks::CorpseConfig {
        own_config: true,
        ..Default::default()
    };
    hit_of(&mut world, id, 5000.0, DamageType::from_raw(11));
    world.sync_deaths();
    world.tick_corpses(CORPSE_CLEANUP_SECONDS - 0.1);
    assert!(world.take_corpse_sinks().is_empty());
}

/// T09-550: `macStopMoving` of a character (the gunners of `5_6_skyislands`) is taken and ends
/// the patrol it was on, like `StopPatrolingMarkers`.
#[test]
fn macstopmoving_of_a_character_ends_its_patrol() {
    let (mut world, puppet, _) = patrol_world(3, &[]);
    let marker = EntityId::new(1001, 0);
    world.action_for_test(
        MacroValue::Entity(puppet),
        "PatrolMarkers",
        &[MacroValue::Entity(marker)],
    );
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    for _ in 0..30 {
        world.think_ai(&physics, &[], &profile, 1.0 / 60.0);
    }
    assert!(world.puppet(puppet).unwrap().patrol.is_patrolling());
    let outcome = world.action_for_test(MacroValue::Entity(puppet), "macStopMoving", &[]);
    assert_eq!(outcome, crate::macros::ActionOutcome::Done);
    assert!(!world.puppet(puppet).unwrap().patrol.is_patrolling());
}

// ---- T09-055: the co-op enemy strength on every hit -------------------------------------------

fn health_lost_by_one_hit(world: &mut GameplayWorld, id: EntityId, amount: f32) -> f32 {
    let before = world.puppet(id).unwrap().health;
    world.damage_targets_mut()[0].receive_damage(crate::projectile::DamageHit {
        impulse: None,
        amount,
        damage_type: DamageType::Punch,
        dealer: TargetId(0),
        direction: Vec3::new(0.0, 0.0, -1.0),
        point: Vec3::ZERO,
    });
    before - world.puppet(id).unwrap().health
}

#[test]
fn a_hit_takes_the_current_strength_of_the_team_into_account() {
    use crate::damage::CoopEnemyStrength;
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(7, 1_000_000, 1_000_000, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    let solo = health_lost_by_one_hit(&mut world, id, 300.0);
    assert!(solo > 0.0);
    world.set_coop_strength(CoopEnemyStrength {
        players: 3,
        extra_enemy_strength: 0,
        enemy_strength_per_player: 50,
    });
    let team = health_lost_by_one_hit(&mut world, id, 300.0);
    // Three players at 50 per cent each: the damage is divided by 1 + 0.01 * 2 * 50 = 2.
    assert!(
        (team * 2.0 - solo).abs() < solo * 0.01,
        "solo {solo}, team {team}"
    );
    world.set_coop_strength(CoopEnemyStrength::SOLO);
    let back = health_lost_by_one_hit(&mut world, id, 300.0);
    assert!(
        (back - solo).abs() < 0.01,
        "a leaver gives the full damage back"
    );
}

#[test]
fn a_session_with_two_seats_divides_the_damage_of_enemies_alive_before_the_second_joined() {
    use crate::coop::PlayerSlot;
    use crate::play::{PlayInput, PlaySession};
    use ss2_world::scene::LevelScene;
    use std::sync::Arc;
    let room = Arc::new(LevelScene::test_room());
    let physics = ss2_world::collision::build_static(&room).unwrap();
    let mut s = PlaySession::new(room, physics);
    let report = s
        .gameplay_mut()
        .spawn_records(&[puppet_record(7, 1_000_000, 1_000_000, 0, 0)]);
    let id = report.entities[0].1.unwrap();
    s.update(&PlayInput::default(), 1.0 / 60.0);
    let solo = health_lost_by_one_hit(s.gameplay_mut(), id, 300.0);
    assert!(s.seat_player(PlayerSlot(1), "Two"));
    s.update(&PlayInput::default(), 1.0 / 60.0);
    let duo = health_lost_by_one_hit(s.gameplay_mut(), id, 300.0);
    // The default 50 per cent per extra player: one more player, a third less damage.
    assert!(
        (duo * 1.5 - solo).abs() < solo * 0.01,
        "solo {solo}, duo {duo}"
    );
    s.unseat_player(PlayerSlot(1));
    s.update(&PlayInput::default(), 1.0 / 60.0);
    let alone = health_lost_by_one_hit(s.gameplay_mut(), id, 300.0);
    assert!(
        (alone - solo).abs() < 0.01,
        "back to one player: {alone} vs {solo}"
    );
}

#[test]
fn the_enemy_multiplier_rule_makes_a_spawner_make_that_many_times_more() {
    // The pure rule is in `coop_rules`; here the session turns two seats and a per-player term
    // into the multiplier the spawners count with.
    use crate::rules::{GameRuleToggles, GameRules};
    let rules = GameRules::new(
        Difficulty::Normal,
        &DifficultyTable::PC,
        GameRuleToggles {
            enemy_multiplier: 2,
            enemy_multiplier_per_player: 100,
            ..GameRuleToggles::SINGLE_PLAYER
        },
    );
    assert_eq!(rules.enemy_multiplier(1), 2);
    assert_eq!(rules.enemy_multiplier(2), 3);
    assert_eq!(
        GameRules::default().enemy_multiplier(4),
        1,
        "the defaults add nothing"
    );
}

/// `DoStartPatroling`/`DoStopPatroling`: the patrol's ability mask and thrust multipliers hold
/// while the brain patrols and only then.
#[test]
fn a_patrol_masks_the_moving_abilities_and_scales_the_thrust_until_it_ends() {
    use crate::motion::{MA_CAN_STRAFE_H, MA_WALK};
    let (mut world, puppet, _) = patrol_world(2, &[]);
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let p = world.puppet_mut(puppet).unwrap();
    p.motion = Some(crate::motion::Motion {
        patrol_thrust: Some((0.1, 5.0)),
        ..crate::motion::tests::walker()
    });
    p.patrol.patrol_abilities = Some(!MA_CAN_STRAFE_H);
    assert_eq!(p.patrol_thrust(), (1.0, 1.0));
    world.action_for_test(
        MacroValue::Entity(puppet),
        "PatrolMarkers",
        &[MacroValue::Entity(EntityId::new(1001, 0))],
    );
    for _ in 0..30 {
        world.think_ai(&physics, &[], &profile, 1.0 / 60.0);
    }
    let p = world.puppet(puppet).unwrap();
    assert_eq!(p.abilities(), MA_WALK);
    assert_eq!(p.patrol_thrust(), (0.1, 5.0));
    world.action_for_test(MacroValue::Entity(puppet), "StopPatrolingMarkers", &[]);
    let p = world.puppet(puppet).unwrap();
    assert_eq!(p.abilities(), MA_WALK | MA_CAN_STRAFE_H);
    assert_eq!(p.patrol_thrust(), (1.0, 1.0));
}

/// The acceleration multiplier reaches the walk: a patrol that accelerates slower is behind.
#[test]
fn a_patrols_acceleration_multiplier_slows_its_start() {
    let walked = |thrust| {
        let (mut world, puppet, _) = patrol_world(2, &[]);
        let physics = QueryWorld::new();
        let profile = AiProfile::default();
        world.puppet_mut(puppet).unwrap().motion = Some(crate::motion::Motion {
            patrol_thrust: thrust,
            ..crate::motion::tests::walker()
        });
        world.action_for_test(
            MacroValue::Entity(puppet),
            "PatrolMarkers",
            &[MacroValue::Entity(EntityId::new(1001, 0))],
        );
        for _ in 0..30 {
            world.think_ai(&physics, &[], &profile, 1.0 / 60.0);
        }
        -world.puppet(puppet).unwrap().position.z
    };
    let (slow, usual) = (walked(Some((0.1, 1.0))), walked(None));
    assert!(slow < usual * 0.9, "{slow} against {usual}");
}

/// T09-104: a patrol turns with its own multiplier and may have its own angle to walk at; both end with it.
#[test]
fn a_patrol_turns_at_its_own_rate_and_walks_at_its_own_angle() {
    // Markers lie ahead (-Z); the puppet starts looking to the side.
    let after = |rotate: f32, angle: Option<f32>| {
        let (mut world, puppet, _) = patrol_world(2, &[]);
        let physics = QueryWorld::new();
        let profile = AiProfile::default();
        let p = world.puppet_mut(puppet).unwrap();
        p.motion = Some(crate::motion::tests::walker());
        p.model_transform = Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2);
        p.patrol.patrol_rotate_speed = rotate;
        p.patrol.patrol_thrust_angle = angle;
        p.patrol.patrol_abilities = Some(!crate::motion::MA_CAN_STRAFE_H);
        assert_eq!(p.patrol.turn_multiplier(), 1.0, "not on patrol yet");
        assert_eq!(p.patrol.thrust_angle(20.0), 20.0);
        world.action_for_test(
            MacroValue::Entity(puppet),
            "PatrolMarkers",
            &[MacroValue::Entity(EntityId::new(1001, 0))],
        );
        for _ in 0..12 {
            world.think_ai(&physics, &[], &profile, 1.0 / 60.0);
        }
        let p = world.puppet(puppet).unwrap();
        let left = facing::heading_of(puppet_forward(p)).abs().to_degrees();
        (left, -p.position.z)
    };
    let (slow, usual, fast) = (after(0.5, None).0, after(1.0, None).0, after(2.0, None).0);
    assert!(slow > usual && usual > fast, "{slow} {usual} {fast}");
    // Free to walk whichever way it faces, it is on its way before it has turned.
    let (held, free) = (after(0.5, Some(1.0)).1, after(0.5, Some(360.0)).1);
    assert!(free > held, "{free} against {held}");
}

/// A marker with a parent stands where its placement, taken in the parent's frame, puts it.
#[test]
fn a_marker_parented_to_another_entity_is_placed_relative_to_it() {
    let turn = ss2_core::math::Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    let place = |translation: [f32; 3], rotation: ss2_core::math::Quat| Transform {
        rotation: rotation.to_array(),
        ..Transform::from_translation(translation)
    };
    let parent = Record {
        placement: Some(place([10.0, 0.0, 0.0], turn)),
        ..Record::new(10, "CStaticModelEntity")
    };
    let marker = Record {
        placement: Some(place([0.0, 0.0, 2.0], ss2_core::math::Quat::IDENTITY)),
        parent: Some(10),
        ..Record::new(11, "SPathMarkerEntity")
    };
    let mut world = GameplayWorld::new();
    let records = [parent, marker];
    let report = world.spawn_records(&records);
    world.collect_patrol_data(None, &records, &report);
    let id = report.entities[1].1.unwrap();
    let marker = world.path_markers().get(id).unwrap();
    assert!(
        (marker.position - Vec3::new(12.0, 0.25, 0.0)).length() < 1e-4,
        "{:?}",
        marker.position
    );
    assert!(marker.rotation.angle_between(turn) < 1e-3);
}

/// The one marker of `1_2_ApproachingVillage` the original moves at boot stands where it puts it; the
/// same number in another level is left alone.
#[test]
fn the_marker_the_original_mends_at_boot_is_moved() {
    let stands = |number: i32, at: [f32; 3]| {
        let marker = Record {
            placement: Some(Transform::from_translation(at)),
            ..Record::new(1, "SPathMarkerEntity")
        }
        .member("CEntity", "1", RecordValue::Int(number.into()));
        let mut world = GameplayWorld::new();
        let records = [marker];
        let report = world.spawn_records(&records);
        world.collect_patrol_data(None, &records, &report);
        let id = report.entities[0].1.unwrap();
        world.path_markers().get(id).unwrap().position
    };
    let mended = Vec3::new(59.5, 9.25, -19.75);
    assert!((stands(3325, [59.1, 9.0, -20.1]) - mended).length() < 1e-4);
    let elsewhere = Vec3::new(5.0, 9.25, 2.0);
    assert!((stands(3325, [5.0, 9.0, 2.0]) - elsewhere).length() < 1e-4);
    let another = Vec3::new(59.1, 9.25, -20.1);
    assert!((stands(3326, [59.1, 9.0, -20.1]) - another).length() < 1e-4);
}

/// A door with a given detector side, turned `yaw` round the y axis, its model 4 m wide.
fn boxed_door(yaw: f32, front: bool, back: bool) -> (GameplayWorld, EntityId) {
    let mut door = door_record(1, [0.0, 0.0, 0.0], false, 1.0, false, "Open")
        .member("SDoorProperties", "2", RecordValue::Int(i64::from(front)))
        .member("SDoorProperties", "3", RecordValue::Int(i64::from(back)))
        .member("SDoorProperties", "18", RecordValue::Float(0.5));
    let turn = Quat::from_rotation_y(yaw);
    door.placement = Some(Transform {
        rotation: turn.to_array(),
        ..Transform::from_translation([0.0, 0.0, 0.0])
    });
    let mut world = GameplayWorld::new();
    let id = world.spawn_records(&[door]).entities[0].1.unwrap();
    world.set_door_model_bounds(id, Vec3::new(-2.0, 0.0, -0.2), Vec3::new(2.0, 3.0, 0.2));
    (world, id)
}

/// Whether a player standing at `at` in the door's own axes starts it opening.
fn opens_from(yaw: f32, front: bool, back: bool, at: Vec3) -> bool {
    let (mut world, id) = boxed_door(yaw, front, back);
    world.think_triggers(0.0, Quat::from_rotation_y(yaw) * at);
    world.door(id).unwrap().state == DoorState::Opening
}

/// T09-806: the detection box reaches the door's width out on each side that detects, and starts
/// the safety offset past the middle on a side that does not.
#[test]
fn a_door_s_detection_box_comes_from_its_model_and_its_sides() {
    for yaw in [0.0, std::f32::consts::FRAC_PI_2] {
        let at = |z: f32| Vec3::new(0.0, 0.0, z);
        assert!(opens_from(yaw, true, false, at(3.5)), "front reaches 4 m");
        assert!(!opens_from(yaw, true, false, at(-1.0)), "back is off");
        assert!(opens_from(yaw, false, true, at(-3.5)));
        assert!(!opens_from(yaw, false, true, at(1.5)));
        assert!(opens_from(yaw, true, true, at(3.5)) && opens_from(yaw, true, true, at(-3.5)));
        assert!(
            !opens_from(yaw, true, true, Vec3::new(3.0, 0.0, 0.0)),
            "not wider than the door"
        );
    }
}

/// T09-806: a door put back at its chapter keeps the box of its model.
#[test]
fn a_door_put_back_keeps_its_detection_box() {
    let (old, id) = boxed_door(0.0, true, false);
    let (mut fresh, fresh_id) = boxed_door(0.0, true, false);
    assert_eq!(id, fresh_id);
    fresh.triggers.remove_area(id);
    old.carry_door_boxes(&mut fresh);
    assert_eq!(fresh.triggers.area(id), old.triggers.area(id));
}

/// T09-805: a patrol's `Die` kills its puppet, but not the level's registered boss.
#[test]
fn a_patrol_that_ends_in_die_does_not_kill_the_boss() {
    for boss in [false, true] {
        let (mut world, puppet, tactics) =
            patrol_world(1, &[patrol_tactic(crate::tactics::OnLastMarker::Die)]);
        let p = world.puppet_mut(puppet).unwrap();
        p.patrol.default_tactic = Some(tactics[0]);
        p.patrol.desired_tactic = Some(tactics[0]);
        p.script.boss = boss;
        let physics = QueryWorld::new();
        let profile = AiProfile::default();
        for _ in 0..600 {
            world.think_ai(&physics, &[], &profile, 1.0 / 60.0);
        }
        assert_eq!(
            world.puppet(puppet).is_some_and(|p| p.alive),
            boss,
            "boss: {boss}"
        );
    }
}

/// A puppet a patrol's `Die` or `Disappear` ends is gone from that tick: the blow that was due then
/// is not struck.
#[test]
fn a_puppet_a_patrol_kills_does_not_strike_in_the_same_tick() {
    use crate::tactics::OnLastMarker;
    for on_last in [OnLastMarker::Die, OnLastMarker::Disappear] {
        let physics = QueryWorld::new();
        let profile = AiProfile::default();
        let marker = Vec3::new(0.0, 0.0, -20.0);
        let player = [marker + Vec3::new(0.0, 0.0, -1.0)];
        let at_marker = || {
            let (mut world, puppet, tactics) = patrol_world(1, &[patrol_tactic(on_last)]);
            world.puppet_mut(puppet).unwrap().position = marker;
            (world, puppet, tactics[0])
        };
        let (mut world, ..) = at_marker();
        let due = (0..600)
            .find(|_| {
                !world
                    .think_ai(&physics, &player, &profile, 1.0 / 60.0)
                    .is_empty()
            })
            .expect("a puppet beside the player strikes");
        let (mut world, puppet, tactic) = at_marker();
        for _ in 1..due {
            world.think_ai(&physics, &player, &profile, 1.0 / 60.0);
        }
        // The tactic is taken a tick early, a step off its only marker: the mover orders the walk.
        let p = world.puppet_mut(puppet).unwrap();
        p.position = marker + Vec3::X;
        p.patrol.desired_tactic = Some(tactic);
        world.think_ai(&physics, &player, &profile, 1.0 / 60.0);
        // The blow is due in the tick the puppet arrives, and the chain ends in `Die`.
        world.puppet_mut(puppet).expect("still walking").position = marker;
        let events = world.think_ai(&physics, &player, &profile, 1.0 / 60.0);
        assert!(world.puppet(puppet).is_none(), "{on_last:?}");
        assert!(events.is_empty(), "{events:?}");
    }
}

/// T09-807: a sitting, crouching, swimming or diving puppet has its eyes where that pose puts them.
#[test]
fn a_puppet_s_eyes_move_with_its_pose() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(1, 100, 100, 0, 0)]);
    let puppet = world.puppet_mut(report.entities[0].1.unwrap()).unwrap();
    puppet.position = Vec3::ZERO;
    puppet.model_transform = Mat4::IDENTITY;
    puppet.body = Some(crate::puppet_body::PuppetBody {
        health_bar: Default::default(),
        stretch: 2.0,
        view_origin: Vec3::Y * 1.5,
        view_sitting: Some(Vec3::Y * 0.8),
        pose_heights: Some(crate::puppet_body::PoseHeights {
            crouch: 0.7,
            swim: 0.4,
            dive: 0.0,
        }),
        shoot_target: Vec3::Y,
        max_health: None,
        healing: None,
        kick: None,
        forces_piercing_to_explode: false,
        piercing_resilience: 1.0,
        bones_move_hulls: false,
        look: None,
    });
    assert_eq!(puppet.eye_point(1.0).y, 3.0);
    for (forced, height) in [(1, 1.4), (3, 0.8), (2, 0.0)] {
        puppet.actions.status.forced_pose = Some(forced);
        assert!(
            (puppet.eye_point(1.0).y - height).abs() < 1e-5,
            "pose {forced}"
        );
    }
    puppet.moments.note_riding(true);
    assert!((puppet.eye_point(1.0).y - 1.6).abs() < 1e-5, "sitting wins");
}

/// T09-831: a puppet with an allowed moving range goes after its foe no farther than that from
/// where it booted, and one with a range of 0 does not move.
#[test]
fn a_puppet_tied_to_a_place_stays_within_its_range() {
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let start = Vec3::new(30.0, 0.0, 5.0);
    for range in [0.0_f32, 6.0] {
        let (mut world, ids) = nav_world(crate::navigation::tests::ring(), &[start], |r| {
            r.member(
                "SPuppetEntity",
                "en_fAllowedMovingRange",
                RecordValue::Float(f64::from(range)),
            )
        });
        let foe = [Vec3::new(30.0, 0.0, 15.0)];
        let mut farthest = 0.0_f32;
        for _ in 0..600 {
            world.think_ai(&physics, &foe, &profile, 1.0 / 60.0);
            farthest = farthest.max(horizontal(world.puppet(ids[0]).unwrap().position, start));
        }
        assert!(farthest <= range + 0.01, "range {range}: went {farthest} m");
        assert!(farthest >= range - 0.5, "range {range}: went {farthest} m");
    }
}

/// T09-831: at the last marker of a patrol that rotates, the puppet turns the way the marker
/// faces, and only then has it reached it.
#[test]
fn a_patrol_turns_to_its_last_marker_s_facing_before_it_ends() {
    let (mut world, puppet, _) = patrol_world(1, &[]);
    let marker = EntityId::new(1001, 0);
    let mut last = *world.path_markers().get(marker).unwrap();
    last.rotation = ss2_core::math::Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    world.insert_marker(marker, last);
    world.puppet_mut(puppet).unwrap().motion = Some(crate::motion::tests::walker());
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    world.action_for_test(
        MacroValue::Entity(puppet),
        "PatrolMarkers",
        &[MacroValue::Entity(marker), MacroValue::Int(1)],
    );
    for _ in 0..1200 {
        world.think_ai(&physics, &[], &profile, 1.0 / 60.0);
        if !world.puppet(puppet).unwrap().patrol.is_patrolling() {
            break;
        }
    }
    let p = world.puppet(puppet).unwrap();
    assert!(!p.patrol.is_patrolling(), "the patrol ended");
    let heading = facing::heading_of(puppet_forward(p)).to_degrees();
    assert!((heading - 90.0).abs() < 1.5, "heading {heading}");
}

/// T09-831: a script gives a patrol's turning multiplier as a whole number too.
#[test]
fn a_patrol_takes_a_whole_number_as_its_turning_multiplier() {
    let (mut world, puppet, _) = patrol_world(1, &[]);
    world.action_for_test(
        MacroValue::Entity(puppet),
        "SetPatrolingRotateSpeedMultiplier",
        &[MacroValue::Int(3)],
    );
    let patrol = &world.puppet(puppet).unwrap().patrol;
    assert_eq!(patrol.patrol_rotate_speed, 3.0);
}

/// T09-831: a flier that drifts while it turns at its last marker does not start the arrival over.
#[test]
fn a_patrol_that_has_arrived_keeps_its_arrival_while_it_turns() {
    let (mut world, puppet, _) = patrol_world(1, &[]);
    let marker = EntityId::new(1001, 0);
    let mut last = *world.path_markers().get(marker).unwrap();
    last.rotation = ss2_core::math::Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    world.insert_marker(marker, last);
    world.puppet_mut(puppet).unwrap().motion = Some(crate::motion::tests::walker());
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    world.action_for_test(
        MacroValue::Entity(puppet),
        "PatrolMarkers",
        &[MacroValue::Entity(marker), MacroValue::Int(1)],
    );
    for _ in 0..1200 {
        world.think_ai(&physics, &[], &profile, 1.0 / 60.0);
        if world.puppet(puppet).unwrap().patrol.has_arrived() {
            break;
        }
    }
    assert!(world.puppet(puppet).unwrap().patrol.has_arrived());
    // Far off, and without a walker's latched braking, as a flier that coasted away.
    let p = world.puppet_mut(puppet).unwrap();
    p.position.x += 100.0;
    p.patrol.brain.as_mut().unwrap().braking = false;
    for _ in 0..120 {
        world.think_ai(&physics, &[], &profile, 1.0 / 60.0);
    }
    assert!(!world.puppet(puppet).unwrap().patrol.is_patrolling());
}

/// T09-855: a dedicated server has no player in slot 0: the areas must not be told he is in them.
#[test]
fn a_server_without_a_host_player_puts_nobody_in_an_area() {
    let mut world = GameplayWorld::new();
    world.spawn_records(&[detector_record(
        1,
        [10.0, 0.0, 0.0],
        None,
        false,
        false,
        2.0,
    )]);
    world.sync_player(1, Vec3::ZERO, true, 100.0);
    assert_eq!(world.think_triggers(0.016, Vec3::new(10.0, 0.0, 0.0)), 0);
}

/// T09-867: a lone player's body does not stand in an area either; he does once he is alive again.
#[test]
fn a_dead_lone_player_sets_no_area_off() {
    let mut world = GameplayWorld::new();
    world.spawn_records(&[detector_record(1, [0.0, 0.0, 0.0], None, false, false, 2.0)]);
    world.sync_player(0, Vec3::ZERO, false, 0.0);
    assert_eq!(world.think_triggers(0.016, Vec3::ZERO), 0);
    world.sync_player(0, Vec3::ZERO, true, 100.0);
    assert_eq!(world.think_triggers(0.016, Vec3::ZERO), 1);
}

/// The script of the Transformer's helicopters as the level builds it: wait a little, ask for the players of the
/// chapter, count them, start the group for that number, wait for ever. `Alone` and `Together` are what it starts.
fn vehicle_count_script() -> std::sync::Arc<ss2_sim::wld_macro::MacroProgram> {
    use ss2_sim::wld_macro::{
        BoolExpr, CompareOp, MacroBlock, MacroFunction, MacroProgram, MacroStatement, MacroVariant,
        ObjExpr,
    };
    let block = |statements| MacroBlock { id: 0, statements };
    let var = |name: &str| ObjExpr::Var(name.into());
    let start = |who: &str| MacroStatement::Action {
        object: var(who),
        name: "RespawnByGroup".into(),
        args: vec![],
        is_async: false,
    };
    let when = |op, k| BoolExpr::Compare {
        op,
        left: var("n"),
        right: ObjExpr::Int(k),
    };
    std::sync::Arc::new(MacroProgram {
        functions: vec![MacroFunction {
            name: "SpawnVehicles".into(),
            class: String::new(),
            body: block(vec![
                MacroStatement::Wait(BoolExpr::Time(ObjExpr::Float(0.1))),
                MacroStatement::Assign {
                    var: "AllPlayers".into(),
                    value: ObjExpr::Call {
                        object: Some(Box::new(var("WorldInfo"))),
                        name: "GetAllPlayersInRange".into(),
                        args: vec![MacroVariant::Var("Chapter".into()), MacroVariant::Int(1000)],
                    },
                },
                MacroStatement::Assign {
                    var: "n".into(),
                    value: ObjExpr::Call {
                        object: None,
                        name: "macGetMembersCount".into(),
                        args: vec![MacroVariant::Var("AllPlayers".into())],
                    },
                },
                MacroStatement::If {
                    clauses: vec![
                        (when(CompareOp::Eq, 1), block(vec![start("Alone")])),
                        (when(CompareOp::Gt, 1), block(vec![start("Together")])),
                    ],
                    otherwise: None,
                },
                MacroStatement::Wait(BoolExpr::False),
            ]),
            handlers: Vec::new(),
        }],
    })
}

/// A level whose script counts the players of `counted` (a chapter of the chain) and a world that has run a second of it
/// with the host alone; how often the script started a group by now.
fn world_that_counted_one_player(
    counted: usize,
) -> (GameplayWorld, impl Fn(&GameplayWorld) -> usize) {
    use crate::macros::MacroValue;
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&chapter_chain_records(1, [10, 11, 12], 20));
    let entity = |k: usize| report.entities[k].1.unwrap();
    let vars = [
        ("WorldInfo", entity(0)),
        ("Chapter", entity(1 + counted)),
        ("Alone", entity(4)),
        ("Together", entity(4)),
    ];
    world.add_macro_instance(
        entity(4),
        vehicle_count_script(),
        "SpawnVehicles",
        vars.into_iter()
            .map(|(k, v)| (k.to_string(), MacroValue::Entity(v)))
            .collect(),
    );
    world.sync_player(0, Vec3::ZERO, true, 100.0);
    for _ in 0..60 {
        world.think_triggers(1.0 / 60.0, Vec3::ZERO);
    }
    let started = |w: &GameplayWorld| {
        w.macros()
            .unsupported()
            .get("Action RespawnByGroup")
            .copied()
            .unwrap_or(0)
    };
    assert_eq!(started(&world), 1, "the script counted the host alone");
    (world, started)
}

/// T08-126: a player who comes into the chapter being played is counted by the script that makes its vehicles.
#[test]
fn a_player_who_comes_in_is_counted_by_the_chapter_s_vehicle_script() {
    let (mut world, started) = world_that_counted_one_player(0);
    world.sync_player(1, Vec3::ZERO, true, 100.0);
    for _ in 0..60 {
        world.think_triggers(1.0 / 60.0, Vec3::ZERO);
    }
    assert_eq!(started(&world), 2, "the group for two players was started");
    // He dies and is born again: nobody new, nothing more.
    world.sync_player(1, Vec3::ZERO, false, 0.0);
    world.set_acting_slot(1);
    world.player_born();
    for _ in 0..60 {
        world.think_triggers(1.0 / 60.0, Vec3::ZERO);
    }
    assert_eq!(started(&world), 2, "a respawn is no new player");
}

/// T08-126: a chapter that is not the one being played makes nothing for a newcomer.
#[test]
fn a_chapter_that_is_not_played_makes_no_vehicle_for_a_newcomer() {
    let (mut world, started) = world_that_counted_one_player(1);
    world.sync_player(1, Vec3::ZERO, true, 100.0);
    for _ in 0..60 {
        world.think_triggers(1.0 / 60.0, Vec3::ZERO);
    }
    assert_eq!(started(&world), 1);
}
