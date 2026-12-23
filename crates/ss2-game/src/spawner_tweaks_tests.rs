//! Tests of the spawner tweak table (T09-345): the reader, the matching, and what a spawner does with its tweaks.

use ss2_sim::{Record, RecordValue, Transform};

use super::*;
use crate::difficulty::{CoopScaling, Difficulty, DifficultyTable, Effective, Milli};
use crate::entities::GameplayWorld;

fn level(conditions: Vec<TweakCondition>) -> LevelTweaks {
    LevelTweaks { conditions }
}

fn condition(owner: TweakOwner, tweaks: Vec<Tweak>) -> TweakCondition {
    TweakCondition {
        reason: String::new(),
        owner,
        tweaks,
    }
}

fn puppet(id: u32) -> Record {
    Record {
        placement: Some(Transform::from_translation([1.0, 2.0, 3.0])),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Grunt".into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
    .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
}

fn spawner(id: u32, owner: u32, total: i64) -> Record {
    Record {
        placement: Some(Transform::from_translation([5.0, 0.0, 0.0])),
        ..Record::new(id, "SSpawnerEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text(String::new()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SSpawnerEntity", "1", RecordValue::Int(total))
    .member("SSpawnerEntity", "2", RecordValue::Int(total))
    .member("SSpawnerEntity", "3", RecordValue::Float(0.0))
    .member("SSpawnerEntity", "4", RecordValue::Float(0.0))
    .member("SSpawnerEntity", "5", RecordValue::Float(0.0))
    .member("SSpawnerEntity", "23", RecordValue::Float(0.0))
    .member("SSpawnerEntity", "120", RecordValue::Ref(Some(owner)))
    .member("SSpawnerEntity", "200", RecordValue::Int(3))
}

/// Two players, each extra one doubling the spawn counts.
fn coop() -> Effective {
    let scaling = CoopScaling::new(Milli::ZERO, Milli::ONE).unwrap();
    Effective::new(DifficultyTable::PC.get(Difficulty::Normal), &scaling, 2).unwrap()
}

fn solo() -> Effective {
    Effective::new(
        DifficultyTable::PC.get(Difficulty::Normal),
        &CoopScaling::NONE,
        1,
    )
    .unwrap()
}

/// A world with a spawner of 3 (id 100, spawnee 200) and one of 3 (id 101, spawnee 201).
fn setup() -> (GameplayWorld, ss2_sim::EntityId, ss2_sim::EntityId) {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[
        spawner(100, 200, 3),
        spawner(101, 201, 3),
        puppet(200),
        puppet(201),
    ]);
    let a = report.entities[0].1.expect("spawner");
    let b = report.entities[1].1.expect("spawner");
    (world, a, b)
}

fn made(world: &mut GameplayWorld, spawner: ss2_sim::EntityId, effective: &Effective) -> usize {
    world.set_enemy_multiplier(i32::from(effective.players()));
    assert!(world.trigger_spawner_simple(spawner, effective));
    let mut n = 0;
    for _ in 0..4000 {
        n += world.think_spawners(0.005).len();
    }
    n
}

#[test]
fn a_condition_by_owner_id_picks_its_spawner_and_folds_its_tweaks_in_order() {
    let (mut world, a, b) = setup();
    let hits = world.apply_spawner_tweaks(&level(vec![condition(
        TweakOwner::Ids(vec![200, 9999]),
        vec![
            Tweak::NoMulti,
            Tweak::ModifyDelays {
                min_delay: 1.0,
                group_delay: 0.5,
                initial_delay: 0.25,
            },
            Tweak::ModifyDelays {
                min_delay: 1.0,
                group_delay: 0.75,
                initial_delay: 0.0,
            },
        ],
    )]));
    assert_eq!(hits, 1);
    let tweaked = world.spawner_tweak_effects(a).unwrap();
    assert!(tweaked.no_multiplier);
    assert_eq!(
        tweaked.delays,
        Some([1.0, 0.75, 0.0]),
        "the later tweak wins"
    );
    assert!(world.spawner_tweak_effects(b).unwrap().is_empty());
}

#[test]
fn a_condition_by_box_matches_strictly_inside() {
    let (mut world, a, b) = setup();
    // The test spawners carry their own placement, (5, 0, 0) (a retail spawner has none and
    // takes its spawnee's).
    let inside = TweakOwner::Location {
        min: [4.0, -1.0, -1.0],
        max: [5.5, 1.0, 1.0],
    };
    let touching = TweakOwner::Location {
        min: [5.0, -1.0, -1.0],
        max: [9.0, 1.0, 1.0],
    };
    assert_eq!(
        world.apply_spawner_tweaks(&level(vec![
            condition(inside, vec![Tweak::IgnoreMax]),
            condition(touching, vec![Tweak::NoMulti]),
        ])),
        2
    );
    let t = world.spawner_tweak_effects(a).unwrap();
    assert!(t.ignore_max && !t.no_multiplier, "a box edge is outside");
    assert!(world.spawner_tweak_effects(b).unwrap().ignore_max);
}

/// The puppet that spawner `a` makes first under `multiplier` with `tweaks` on its own name.
fn first_made(multiplier: i32, tweaks: Vec<Tweak>) -> (GameplayWorld, ss2_sim::EntityId) {
    let named = puppet(200)
        .member(
            "SPuppetEntity",
            "en_idPuppet",
            RecordValue::Text("BoneSnake".into()),
        )
        .member("SPuppetEntity", "1102", RecordValue::Int(1));
    let mut world = GameplayWorld::new();
    let a = world.spawn_records(&[spawner(100, 200, 3), named]).entities[0]
        .1
        .expect("spawner");
    let owner = |name: &str| TweakOwner::Name(name.into());
    let hits = world.apply_spawner_tweaks(&level(vec![
        condition(owner("bonesnake"), tweaks),
        condition(owner("SLeggedCharacterEntity"), vec![Tweak::NoMulti]),
        condition(owner("BoneSnake_Big"), vec![Tweak::NoMulti]),
    ]));
    assert_eq!(hits, 1);
    assert!(!world.spawner_tweak_effects(a).unwrap().no_multiplier);
    world.set_enemy_multiplier(multiplier);
    assert!(world.trigger_spawner_simple(a, &solo()));
    let made = (0..400).find_map(|_| world.think_spawners(0.005).first().copied());
    (world, made.expect("a puppet"))
}

#[test]
fn a_condition_by_name_changes_the_enemy_itself_only_under_a_multiplier() {
    use crate::senses::Sensitivity;
    let tweaks = || {
        vec![
            Tweak::NoAutoPatrol(false),
            Tweak::PatrolSpeed(2.0),
            Tweak::ChangeSenseRange(200.0),
            Tweak::ThreatSensitivity(6),
            Tweak::NullTactics,
        ]
    };
    let (world, id) = first_made(2, tweaks());
    let puppet = world.puppet(id).unwrap();
    assert!(!puppet.patrol.auto_patrol);
    assert!((puppet.patrol.patrol_speed - 2.0).abs() < 1e-6);
    assert!((puppet.senses.sense_range - 200.0).abs() < 1e-6);
    assert_eq!(puppet.senses.sensitivity, Sensitivity::LongSighted);
    let (world, id) = first_made(1, tweaks());
    let puppet = world.puppet(id).unwrap();
    assert!(puppet.patrol.auto_patrol);
    assert!((puppet.patrol.patrol_speed - 1.0).abs() < 1e-6);
    assert!(puppet.senses.sense_range < 0.0);
    assert_eq!(puppet.senses.sensitivity, Sensitivity::Standard);
}

#[test]
fn a_single_player_session_never_meets_a_tweak() {
    let (mut world, a, _) = setup();
    world.apply_spawner_tweaks(&level(vec![condition(
        TweakOwner::Ids(vec![200]),
        vec![Tweak::IncreaseMulti(5.0)],
    )]));
    assert_eq!(
        made(&mut world, a, &solo()),
        3,
        "the stored count, unchanged"
    );
}

#[test]
fn under_a_multiplier_no_multi_keeps_the_stored_count_and_the_others_scale() {
    let (mut world, a, b) = setup();
    world.apply_spawner_tweaks(&level(vec![condition(
        TweakOwner::Ids(vec![200]),
        vec![Tweak::NoMulti],
    )]));
    assert_eq!(made(&mut world, a, &coop()), 3, "a no-multiplier spawner");
    assert_eq!(made(&mut world, b, &coop()), 6, "an untweaked one doubles");

    let (mut world, a, _) = setup();
    world.apply_spawner_tweaks(&level(vec![condition(
        TweakOwner::Ids(vec![200]),
        vec![Tweak::Reduce(0.5)],
    )]));
    assert_eq!(made(&mut world, a, &coop()), 3, "6 reduced by half");
}

/// The seconds at which spawner `a` makes its puppets under `multiplier`.
fn times(multiplier: i32, delay: f32, tweaks: Vec<Tweak>) -> Vec<f32> {
    let mut slow = spawner(100, 200, 3);
    for m in &mut slow.members {
        if ["4", "5"].contains(&m.name.as_str()) {
            m.value = RecordValue::Float(delay.into());
        }
        if m.name == "1" && m.owner == "SSpawnerEntity" {
            m.value = RecordValue::Int(1); // one at a time
        }
    }
    let mut world = GameplayWorld::new();
    let a = world.spawn_records(&[slow, puppet(200)]).entities[0]
        .1
        .expect("spawner");
    world.apply_spawner_tweaks(&level(vec![condition(TweakOwner::Ids(vec![200]), tweaks)]));
    world.set_enemy_multiplier(multiplier);
    assert!(world.trigger_spawner_simple(a, &solo()));
    let mut at = Vec::new();
    for i in 0..8000 {
        at.extend(world.think_spawners(0.005).iter().map(|_| i as f32 * 0.005));
    }
    at
}

#[test]
fn a_multiplier_paces_a_spawner_by_the_health_of_what_it_makes() {
    // 100 health is one a second by the curve, slower when the level says so; alone it is the level's.
    let gap = |t: &[f32]| t[1] - t[0];
    let alone = times(1, 0.2, Vec::new());
    assert_eq!(alone.len(), 3);
    assert!((gap(&alone) - 0.26).abs() < 0.03, "{alone:?}");
    let twice = times(2, 0.2, Vec::new());
    assert_eq!(twice.len(), 6);
    assert!((gap(&twice) - 1.06).abs() < 0.03, "{twice:?}");
    assert!(twice[0] < 0.6, "the first wait is at most half a second");
    let slow = times(2, 3.0, Vec::new());
    assert!((gap(&slow) - 3.06).abs() < 0.03, "{slow:?}");
}

#[test]
fn a_tweak_of_the_delays_wins_over_the_curves() {
    let t = times(
        2,
        3.0,
        vec![Tweak::ModifyDelays {
            min_delay: 0.0,
            group_delay: 0.0,
            initial_delay: 0.0,
        }],
    );
    assert_eq!(t.len(), 6);
    assert!(t[5] < 1.0 + 3.0 * 6.0 && t[0] < 0.1, "{t:?}");
}

#[test]
fn under_a_multiplier_the_delays_of_a_tweak_replace_the_stored_ones() {
    let (mut world, a, _) = setup();
    world.apply_spawner_tweaks(&level(vec![condition(
        TweakOwner::Ids(vec![200]),
        vec![Tweak::ModifyDelays {
            min_delay: 0.0,
            group_delay: 0.0,
            initial_delay: 10.0,
        }],
    )]));
    world.set_enemy_multiplier(2);
    assert!(world.trigger_spawner_simple(a, &coop()));
    let early: usize = (0..1000).map(|_| world.think_spawners(0.005).len()).sum();
    assert_eq!(early, 0, "nothing in the first 5 s of a 10 s initial delay");
}

#[test]
fn a_tweak_file_of_the_install_reads_and_gives_the_two_focus_levels_their_tweaks() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let table = SpawnerTweakTable::read(&vfs).unwrap();
    assert_eq!(table.level_count(), 31);
    let all: usize = [
        "1_4_ApproachingCity",
        "1_1_Jungle",
        "1_2_ApproachingVillage",
    ]
    .iter()
    .map(|l| table.for_level(l).conditions.len())
    .sum();
    assert_eq!(all, 5 + 1 + 2);

    // 1_1_jungle: one owner-id condition, a no-multiplier tweak.
    let jungle = table.for_level("1_1_jungle");
    assert_eq!(jungle.conditions.len(), 1);
    assert_eq!(jungle.conditions[0].owner, TweakOwner::Ids(vec![2165]));
    assert_eq!(jungle.conditions[0].tweaks, vec![Tweak::NoMulti]);

    // 1_2_ApproachingVillage: a no-multiplier tweak and an ignore-max one.
    let village = table.for_level("1_2_approachingvillage");
    assert_eq!(village.conditions.len(), 2);
    assert_eq!(village.conditions[0].owner, TweakOwner::Ids(vec![2598]));
    assert_eq!(village.conditions[0].tweaks, vec![Tweak::NoMulti]);
    assert_eq!(village.conditions[1].owner, TweakOwner::Ids(vec![3000]));
    assert_eq!(village.conditions[1].tweaks, vec![Tweak::IgnoreMax]);

    // T09-788: the table names a level by its world, whose folder (the id) may have another name.
    let suburbs = crate::chapter_maxes::world_name(&vfs, "1_5_city_suburbs");
    assert!(!table.for_level(&suburbs).conditions.is_empty());
    assert!(table.for_level("1_5_city_suburbs").conditions.is_empty());

    // A level with no table gives an empty one; the whole file has 98 tweaks.
    assert!(table.for_level("no_such_level").conditions.is_empty());
    assert_eq!(table.tweak_count(), 98);
}

#[test]
fn the_tweaks_of_the_two_focus_levels_find_their_spawners() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let table = SpawnerTweakTable::read(&vfs).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    for (id, matched, no_multi, ignore_max) in
        [("1_1_jungle", 1, 1, 0), ("1_2_ApproachingVillage", 2, 1, 1)]
    {
        let info = levels
            .iter()
            .find(|l| l.id.eq_ignore_ascii_case(id))
            .unwrap_or_else(|| panic!("no level {id}"));
        let bytes = ss2_vfs::Vfs::read(&vfs, &info.wld).unwrap();
        let mut world = GameplayWorld::new();
        world.spawn_level(&bytes).unwrap();
        assert_eq!(
            world.apply_spawner_tweaks(&table.for_level(&info.id)),
            matched,
            "{id}: spawners a condition found"
        );
        let all: Vec<_> = world
            .spawner_ids()
            .filter_map(|s| world.spawner_tweak_effects(s))
            .collect();
        assert_eq!(all.iter().filter(|t| t.no_multiplier).count(), no_multi);
        assert_eq!(all.iter().filter(|t| t.ignore_max).count(), ignore_max);
    }
}
