//! Tests of the spawner state machine (`entities_spawners`, T09-083): the cost of the hops, the
//! counting events, the slot check and the credit of deaths and pickups.

use ss2_sim::{EntityId, Record, RecordValue, Transform};

use super::*;
use crate::ai::AiProfile;
use crate::difficulty::{CoopScaling, Difficulty, DifficultyTable, Effective};
use crate::model_clips::{BlastEvent, BlastKind, Clip, ModelClips};
use crate::spawn_shapes::Placement;
use ss2_physics::query::QueryWorld;

struct Spec {
    total: i64,
    group: i64,
    initial: f64,
    single: f64,
    group_delay: f64,
    death: f64,
    limit_type: i64,
}

impl Spec {
    /// A spawner of `total` in groups of `group` with every delay 0 and the evil limit type.
    fn new(total: i64, group: i64) -> Self {
        Self {
            total,
            group,
            initial: 0.0,
            single: 0.0,
            group_delay: 0.0,
            death: 0.0,
            limit_type: 3,
        }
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

fn spawner(id: u32, owner: u32, spec: &Spec) -> Record {
    Record {
        placement: Some(Transform::from_translation([5.0, 0.0, 0.0])),
        ..Record::new(id, "SSpawnerEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text(String::new()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SSpawnerEntity", "1", RecordValue::Int(spec.group))
    .member("SSpawnerEntity", "2", RecordValue::Int(spec.total))
    .member("SSpawnerEntity", "3", RecordValue::Float(spec.initial))
    .member("SSpawnerEntity", "4", RecordValue::Float(spec.single))
    .member("SSpawnerEntity", "5", RecordValue::Float(spec.group_delay))
    .member("SSpawnerEntity", "23", RecordValue::Float(spec.death))
    .member("SSpawnerEntity", "120", RecordValue::Ref(Some(owner)))
    .member("SSpawnerEntity", "200", RecordValue::Int(spec.limit_type))
}

fn world_with(spec: &Spec) -> (GameplayWorld, EntityId) {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[spawner(100, 200, spec), puppet(200)]);
    let id = report.entities[0].1.expect("the spawner is spawned");
    (world, id)
}

fn effective() -> Effective {
    Effective::new(
        DifficultyTable::PC.get(Difficulty::Normal),
        &CoopScaling::NONE,
        1,
    )
    .unwrap()
}

const TICK: f64 = 0.005;

/// Step the spawners in 5 ms ticks for `seconds`, returning when each spawnee was made.
fn run_for(world: &mut GameplayWorld, seconds: f64) -> Vec<(f64, EntityId)> {
    let until = world.spawner_time() + seconds;
    let mut made = Vec::new();
    while world.spawner_time() < until - 1e-9 {
        let spawned = world.think_spawners(TICK as f32);
        let now = world.spawner_time();
        made.extend(spawned.into_iter().map(|id| (now, id)));
    }
    made
}

fn near(a: f64, b: f64) {
    assert!((a - b).abs() <= TICK + 1e-6, "{a:.4} s is not {b:.4} s");
}

fn hops(n: f64) -> f64 {
    n * f64::from(HOP_SECONDS)
}

/// T09-560: under a co-op count scaling an evil spawner makes more than its stored count, except in
/// the three arena levels, whose spawners the original never multiplies.
#[test]
fn the_spawners_of_the_arena_levels_are_never_multiplied() {
    use crate::difficulty::Milli;
    let scaled = Effective::new(
        DifficultyTable::PC.get(Difficulty::Normal),
        &CoopScaling::new(Milli::ZERO, Milli::from_thousandths(1000)).unwrap(),
        2,
    )
    .unwrap();
    let made = |arena: bool| {
        let (mut world, id) = world_with(&Spec::new(4, 8));
        world.set_arena_level(arena);
        assert!(world.trigger_spawner_simple(id, &scaled));
        run_for(&mut world, 3.0).len()
    };
    assert_eq!(made(false), 8, "a plain level doubles it for two players");
    assert_eq!(made(true), 4, "an arena keeps the stored count");
    for level in [
        "7_3_arenas_desertstadium",
        "7_4_Arenas_JungleStadium",
        "7_5_arenas_lavastadium",
    ] {
        assert!(is_arena_level(level), "{level}");
    }
    assert!(!is_arena_level("7_2_city_part_ii"));
    assert!(!is_arena_level("7_7_mental"));
}

#[test]
fn a_simple_spawner_makes_one_every_delay_plus_three_hops() {
    // The kamikaze spawner of `Demo_0003` (single delay 1.3, group 8) makes one every 1.37 s.
    let (mut world, id) = world_with(&Spec {
        single: 1.3,
        group_delay: 1.0,
        ..Spec::new(4, 8)
    });
    assert!(world.trigger_spawner_simple(id, &effective()));
    let made = run_for(&mut world, 6.0);
    assert_eq!(made.len(), 4);
    near(made[0].0, hops(3.0));
    for pair in made.windows(2) {
        near(pair[1].0 - pair[0].0, 1.3 + hops(3.0));
    }
    // A delay of 0 still costs the hops: `Demo_0001`'s pair of kamikazes is 0.065 s apart.
    let (mut world, id) = world_with(&Spec::new(3, 3));
    assert!(world.trigger_spawner_simple(id, &effective()));
    let made = run_for(&mut world, 1.0);
    assert_eq!(made.len(), 3);
    near(made[1].0 - made[0].0, hops(3.0));
    near(made[2].0 - made[1].0, hops(3.0));
}

#[test]
fn a_maintain_group_refill_pays_the_death_delay_the_single_delay_and_five_hops() {
    // `spawner-state-machine.md` test vector 2: group 2, delays initial 0, single 1, death 3: a death
    // at t = 10 refills at 10 + 3 + 1, plus the hops (8, 10, 7, 5, 3).
    let (mut world, id) = world_with(&Spec {
        single: 1.0,
        group_delay: 1.0,
        death: 3.0,
        ..Spec::new(6, 2)
    });
    assert!(world.trigger_spawner_maintain_group(id, &effective()));
    let first = run_for(&mut world, 10.0);
    assert_eq!(first.len(), 2, "the first group, then it waits for a death");
    assert_eq!(world.spawner_state(id).unwrap().0, "WaitDeath");
    let at = world.spawner_time();
    world.credit_spawnee_death(first[0].1);
    let refill = run_for(&mut world, 6.0);
    assert_eq!(refill.len(), 1);
    near(refill[0].0 - at, 3.0 + 1.0 + hops(5.0));
}

#[test]
fn the_spawn_counting_events_follow_the_spawnee_available_event() {
    let (mut world, id) = world_with(&Spec {
        single: 0.1,
        group_delay: 0.2,
        ..Spec::new(4, 2)
    });
    world.set_event_log(true);
    assert!(world.trigger_spawner_simple(id, &effective()));
    let _ = run_for(&mut world, 2.0);
    let counts = world.named_event_counts();
    assert_eq!(counts.get("SpawneeAvailable"), Some(&4));
    assert_eq!(counts.get("OneSpawned"), Some(&4));
    assert_eq!(counts.get("GroupSpawned"), Some(&2), "every second spawnee");
    assert_eq!(counts.get("AllSpawned"), Some(&1), "at the total");
    let log: Vec<String> = world
        .take_event_log()
        .into_iter()
        .map(|(name, _)| name)
        .filter(|n| !n.starts_with("Spawner start"))
        .collect();
    assert_eq!(
        &log[..5],
        [
            "SpawneeAvailable",
            "OneSpawned",
            "SpawneeAvailable",
            "OneSpawned",
            "GroupSpawned"
        ],
        "each spawnee is announced, then counted"
    );
}

#[test]
fn a_picked_item_counts_for_its_spawner_and_wakes_the_first_waiting_one() {
    let (mut world, id) = world_with(&Spec {
        single: 0.1,
        group_delay: 0.1,
        limit_type: 4,
        ..Spec::new(6, 2)
    });
    assert!(world.trigger_spawner_maintain_group(id, &effective()));
    let made = run_for(&mut world, 2.0);
    assert_eq!(made.len(), 2);
    world.credit_spawnee_pick(made[0].1);
    world.credit_spawnee_pick(made[1].1);
    let counts = world.named_event_counts();
    assert_eq!(counts.get("OnePicked"), Some(&2));
    assert_eq!(counts.get("GroupPicked"), Some(&1));
    assert_eq!(counts.get("AllPicked"), None, "2 of 6");
    assert_eq!(counts.get("OneKilled"), None, "a pick is not a kill");
    // The pick releases the slot, which pokes the first spawner of the misc container: here the
    // same spawner, whose `CommonEntryPoint` finds two missing and refills them (entry, single
    // delay, `StartSpawning`, slot check, spawn: four hops). It never went through the death delay.
    let at = world.spawner_time();
    let refill = run_for(&mut world, 1.0);
    assert!(!refill.is_empty());
    near(refill[0].0 - at, 0.1 + hops(4.0));
}

/// T09-020e: a respawn-by-group spawner makes its next group once the whole group is picked, as
/// once it is dead (the crossbow arrows of `5_7_bossarena`).
#[test]
fn a_respawn_by_group_spawner_makes_the_next_group_once_all_are_picked() {
    let (mut world, id) = world_with(&Spec {
        single: 0.1,
        group_delay: 0.1,
        death: 2.0,
        limit_type: 4,
        ..Spec::new(6, 2)
    });
    assert!(world.trigger_spawner_respawn_by_group(id, &effective()));
    let made = run_for(&mut world, 2.0);
    assert_eq!(made.len(), 2, "the first group");
    world.credit_spawnee_pick(made[0].1);
    assert!(
        run_for(&mut world, 5.0).is_empty(),
        "one of the group is left"
    );
    world.credit_spawnee_pick(made[1].1);
    let next = run_for(&mut world, 5.0);
    assert_eq!(next.len(), 2, "the next group");
}

#[test]
fn a_spawnee_made_by_spawn_one_counts_when_it_dies() {
    // T09-162: such a spawner runs no procedure, and a script still waits for its `AllKilled`.
    let (mut world, id) = world_with(&Spec::new(1, 1));
    let made = world.trigger_spawner_spawn_one(id).expect("made at once");
    world.puppet_mut(made).unwrap().alive = false;
    assert_eq!(world.sync_deaths(), 1);
    let counts = world.named_event_counts();
    assert_eq!(counts.get("OneKilled"), Some(&1));
    assert_eq!(counts.get("AllKilled"), Some(&1));
}

#[test]
fn the_waiting_container_holds_a_running_evil_spawner_until_it_has_made_them_all() {
    let (mut world, id) = world_with(&Spec::new(2, 1));
    assert_eq!(world.spawn_slot_waiting(), [0, 0, 0]);
    assert!(world.trigger_spawner_simple(id, &effective()));
    assert_eq!(world.spawn_slot_waiting(), [1, 0, 0]);
    let _ = run_for(&mut world, 1.0);
    assert_eq!(
        world.spawn_slot_waiting(),
        [0, 0, 0],
        "all spawned: released"
    );
}

#[test]
fn a_refused_spawner_retries_every_half_second_until_a_death_hands_the_lag_back() {
    // Enemy multiplier 2 turns the lag-factor gate on: lag factor 1 per enemy, one enemy at once.
    let (mut world, id) = world_with(&Spec::new(2, 1));
    world.set_enemy_multiplier(2);
    world.set_level_spawn_limit(Some(LevelLimit::Fixed(1)));
    assert!(world.trigger_spawner_simple(id, &effective()));
    let made = run_for(&mut world, 3.0);
    assert_eq!(
        made.len(),
        1,
        "the first fills the limit, the second would pass it"
    );
    assert_eq!(world.enemy_lag_factor(), 1.0);
    let (_, due) = world.spawner_state(id).unwrap();
    assert!(due.is_some(), "a refused spawner keeps polling");
    let at = world.spawner_time();
    world.credit_spawnee_death(made[0].1);
    assert_eq!(
        world.enemy_lag_factor(),
        0.0,
        "the dead spawnee's share is returned"
    );
    // A multiplied enemy of 100 health comes after a second (T09-782), waited again by every attempt.
    let later = run_for(&mut world, 3.0);
    assert_eq!(later.len(), 1, "allowed at the next attempt");
    assert!(later[0].0 - at <= f64::from(SLOT_RETRY_SECONDS) + 1.0 + hops(6.0) + 2.0 * TICK);
}

/// T09-788: what a multiplied spawner of `total` has made when it is held back.
fn made_at_once(world: &mut GameplayWorld, id: EntityId) -> usize {
    world.set_enemy_multiplier(2);
    assert!(world.trigger_spawner_simple(id, &effective()));
    run_for(world, 90.0).len()
}

#[test]
fn a_multiplied_level_holds_as_many_enemies_as_its_limit_says() {
    // Thirty twice over, all wanted at once: the limit itself is still allowed.
    let limited = |limit, percent| {
        let (mut world, id) = world_with(&Spec::new(30, 1));
        world.set_level_spawn_limit(limit);
        world.set_enemy_max_multiplier(percent);
        made_at_once(&mut world, id)
    };
    assert_eq!(limited(Some(LevelLimit::Scaled(20)), 100), 20);
    assert_eq!(limited(Some(LevelLimit::Scaled(20)), 50), 10);
    assert_eq!(limited(None, 50), 30, "no limit stored: thirty, unscaled");
}

#[test]
fn the_current_chapters_own_limit_holds_where_the_file_has_none() {
    let info = Record::new(1, "CWorldInfoEntity").member(
        "CWorldInfoEntity",
        "2",
        RecordValue::Ref(Some(2)),
    );
    let chapter = |evil| {
        Record {
            placement: Some(Transform::from_translation([0.0, 0.0, 0.0])),
            ..Record::new(2, "CChapterInfoEntity")
        }
        .member("CChapterInfoEntity", "6", RecordValue::Int(evil))
        .member(
            "CChapterInfoEntity",
            "7",
            RecordValue::Text("Chapter007".into()),
        )
    };
    let made = |evil| {
        let mut world = GameplayWorld::new();
        let records = [
            info.clone(),
            chapter(evil),
            spawner(100, 200, &Spec::new(30, 1)),
            puppet(200),
        ];
        let report = world.spawn_records(&records);
        assert_eq!(world.first_chapter_name(), "Chapter007");
        world.start_first_chapter();
        made_at_once(&mut world, report.entities[2].1.unwrap())
    };
    assert_eq!(made(7), 7);
    assert_eq!(made(10_000), 30, "ten thousand means none");
}

#[test]
fn a_turret_under_a_multiplier_comes_at_once_and_takes_no_place() {
    let slow = Spec {
        initial: 5.0,
        single: 5.0,
        group_delay: 5.0,
        ..Spec::new(3, 2)
    };
    let turret = Record {
        class: "STurretCharacterEntity".into(),
        ..puppet(200)
    };
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[spawner(100, 200, &slow), turret]);
    let id = report.entities[0].1.unwrap();
    world.set_enemy_multiplier(3);
    world.set_level_spawn_limit(Some(LevelLimit::Fixed(1)));
    assert!(world.trigger_spawner_simple(id, &effective()));
    let made = run_for(&mut world, 6.0);
    assert_eq!(made.len(), 3, "not multiplied, not held back");
    // Its group is 1 from now on, for the events too.
    assert_eq!(world.named_event_counts().get("GroupSpawned"), Some(&3));
    assert!(made[0].0 < 0.2, "no first wait: {}", made[0].0);
    assert_eq!(world.enemy_lag_factor(), 0.0);
}

#[test]
fn with_the_single_player_multiplier_nothing_is_refused_and_the_lag_factor_round_trips() {
    let (mut world, id) = world_with(&Spec::new(3, 3));
    world.set_level_spawn_limit(Some(LevelLimit::Fixed(1)));
    assert!(world.trigger_spawner_simple(id, &effective()));
    let made = run_for(&mut world, 1.0);
    assert_eq!(
        made.len(),
        3,
        "the occupied containers are never filled: nothing to refuse"
    );
    assert_eq!(
        world.enemy_lag_factor(),
        3.0,
        "an evil spawn adds its lag factor unconditionally"
    );
    for (_, spawnee) in &made {
        world.credit_spawnee_death(*spawnee);
    }
    assert_eq!(world.enemy_lag_factor(), 0.0);
}

#[test]
fn a_further_spawn_group_queues_on_the_running_spawner_not_a_second_runtime() {
    let (mut world, id) = world_with(&Spec::new(4, 2));
    assert!(world.trigger_spawner_group(id, &effective()));
    let made = run_for(&mut world, 1.0);
    assert_eq!(made.len(), 2, "one group");
    assert!(world.trigger_spawner_group(id, &effective()));
    assert_eq!(world.spawner_count(), 1);
    let more = run_for(&mut world, 1.0);
    assert_eq!(more.len(), 2, "the second group");
    assert_eq!(world.running_spawner_count(), 0);
}

// ---- T09-075: where and what the spawnees are -------------------------------------------------

use ss2_sim::RecordMember;

fn object(id: u32, class: &str, members: &[(&str, &str, RecordValue)]) -> Record {
    let mut r = Record::new(id, class);
    r.members = members
        .iter()
        .map(|(owner, name, v)| RecordMember::new(owner, name, v.clone()))
        .collect();
    r
}

fn with_member(mut record: Record, owner: &str, name: &str, value: RecordValue) -> Record {
    record.members.push(RecordMember::new(owner, name, value));
    record
}

fn x_of(world: &GameplayWorld, id: EntityId) -> f32 {
    world.puppet(id).expect("a live puppet").position.x
}

fn puppet_with_health(id: u32, health: i64) -> Record {
    let mut r = puppet(id);
    for m in &mut r.members {
        if m.owner == "SPuppetEntity" && (m.name == "en_slHealth" || m.name == "en_slHealthMax") {
            m.value = RecordValue::Int(health);
        }
    }
    r
}

fn line_formation() -> (u32, Record) {
    (
        900,
        object(
            900,
            "CLineFormation",
            &[("CLineFormation", "1", RecordValue::Float(10.0))],
        ),
    )
}

#[test]
fn a_line_formation_spreads_the_copies_around_the_spawner_placement() {
    let mut world = GameplayWorld::new();
    world.set_spawner_objects([line_formation()].into());
    let spec = Spec::new(3, 3);
    let spawner = with_member(
        spawner(100, 200, &spec),
        "SSpawnerEntity",
        "54",
        RecordValue::Ref(Some(900)),
    );
    let report = world.spawn_records(&[spawner, puppet(200)]);
    let id = report.entities[0].1.unwrap();
    assert_eq!(world.spawn_feature_counts().formations, [1, 0, 0, 0, 0]);
    assert!(world.trigger_spawner_simple(id, &effective()));
    let made = run_for(&mut world, 1.0);
    let xs: Vec<f32> = made.iter().map(|(_, e)| x_of(&world, *e)).collect();
    // The spawner stands at x = 5: the line is 10 long, centred there.
    assert_eq!(xs, [0.0, 5.0, 10.0]);
}

#[test]
fn a_group_spawner_gives_its_formation_the_group_size_not_the_total() {
    let mut world = GameplayWorld::new();
    world.set_spawner_objects([line_formation()].into());
    // Total 4 in groups of 2: slots 0 and 1 of a 2-slot line, twice.
    let spawner = with_member(
        with_member(
            spawner(100, 200, &Spec::new(4, 2)),
            "SSpawnerEntity",
            "54",
            RecordValue::Ref(Some(900)),
        ),
        "SSpawnerEntity",
        "en_bGroupSpawner",
        RecordValue::Int(1),
    );
    let report = world.spawn_records(&[spawner, puppet(200)]);
    let id = report.entities[0].1.unwrap();
    assert!(world.trigger_spawner_simple(id, &effective()));
    let made = run_for(&mut world, 2.0);
    let xs: Vec<f32> = made.iter().map(|(_, e)| x_of(&world, *e)).collect();
    assert_eq!(xs, [0.0, 10.0, 0.0, 10.0]);
}

#[test]
fn a_multi_spawner_makes_its_templates_by_weight() {
    let mut world = GameplayWorld::new();
    let weighted = |id: u32, template: u32, weight: i64| {
        (
            id,
            object(
                id,
                "CWeightedSpawnTemplate",
                &[
                    (
                        "CWeightedSpawnTemplate",
                        "4",
                        RecordValue::Ref(Some(template)),
                    ),
                    ("CWeightedSpawnTemplate", "3", RecordValue::Int(weight)),
                ],
            ),
        )
    };
    world.set_spawner_objects(
        [
            (
                950,
                object(
                    950,
                    "CSpawnTemplateProvider",
                    &[(
                        "CSpawnTemplateProvider",
                        "1",
                        RecordValue::List(vec![
                            RecordValue::Ref(Some(951)),
                            RecordValue::Ref(Some(952)),
                        ]),
                    )],
                ),
            ),
            weighted(951, 210, 2),
            weighted(952, 211, 1),
        ]
        .into(),
    );
    // The owner of the spawner is the multi-spawner; its two templates are puppets of 100 and 200
    // health marked as multi-spawner templates (dormant: never live themselves).
    let multi = Record::new(300, "SMultiSpawnerEntity")
        .member("SMultiSpawnerProperties", "2", RecordValue::Ref(Some(950)))
        .member("SMultiSpawnerProperties", "3", RecordValue::Int(0))
        .member("SMultiSpawnerProperties", "4", RecordValue::Float(0.5));
    let template = |id: u32, health: i64| {
        puppet_with_health(id, health).member("SPuppetEntity", "40", RecordValue::Int(1))
    };
    let spec = Spec::new(6, 6);
    let report = world.spawn_records(&[
        spawner(100, 300, &spec),
        multi,
        template(210, 100),
        template(211, 200).member(
            "SPuppetEntity",
            "en_pppPuppetParams",
            RecordValue::Text("second.ep".into()),
        ),
    ]);
    let id = report.entities[0].1.unwrap();
    // A listed template is a kind of the level too, so that its file is read and its copies are
    // equipped from it.
    assert_eq!(world.puppet_kinds(), [("second.ep".to_owned(), None)]);
    assert_eq!(world.puppet_count(), 0, "the templates are dormant");
    assert_eq!(world.spawn_feature_counts().multi_spawners, 1);
    assert!(world.trigger_spawner_simple(id, &effective()));
    let made = run_for(&mut world, 2.0);
    let health: Vec<f32> = made
        .iter()
        .map(|(_, e)| world.puppet(*e).unwrap().health)
        .collect();
    // Weights (2, 1) over six spawnees: A, A, B, A, A, B.
    assert_eq!(health, [100.0, 100.0, 200.0, 100.0, 100.0, 200.0]);
}

/// T08-110: a level whose multi-spawner (300, spawner 100) makes three kinds, each named by a
/// parameter file the way a level's records name it (a file, not text).
fn multi_of_three_kinds() -> (GameplayWorld, EntityId) {
    let mut world = GameplayWorld::new();
    let weighted = |id: u32, template: u32| {
        (
            id,
            object(
                id,
                "CWeightedSpawnTemplate",
                &[
                    (
                        "CWeightedSpawnTemplate",
                        "4",
                        RecordValue::Ref(Some(template)),
                    ),
                    ("CWeightedSpawnTemplate", "3", RecordValue::Int(1)),
                ],
            ),
        )
    };
    let provider = object(
        950,
        "CSpawnTemplateProvider",
        &[(
            "CSpawnTemplateProvider",
            "1",
            RecordValue::List(vec![
                RecordValue::Ref(Some(951)),
                RecordValue::Ref(Some(952)),
                RecordValue::Ref(Some(953)),
            ]),
        )],
    );
    world.set_spawner_objects(
        [
            (950, provider),
            weighted(951, 210),
            weighted(952, 211),
            weighted(953, 212),
        ]
        .into(),
    );
    let multi = Record::new(300, "SMultiSpawnerEntity").member(
        "SMultiSpawnerProperties",
        "2",
        RecordValue::Ref(Some(950)),
    );
    let template = |id: u32, health: i64, file: &str| {
        puppet_with_health(id, health)
            .member("SPuppetEntity", "40", RecordValue::Int(1))
            .member(
                "SPuppetEntity",
                "en_pppPuppetParams",
                RecordValue::File(file.into()),
            )
    };
    let report = world.spawn_records(&[
        spawner(100, 300, &Spec::new(6, 6)),
        multi,
        template(210, 100, "Content/Grunt.ep"),
        template(211, 200, "Content/Beast.ep"),
        template(212, 300, "Content/Hugo.ep"),
    ]);
    (world, report.entities[0].1.unwrap())
}

/// T08-110: a level's records name the parameter file as a file, and a multi-spawner's own record
/// names none and is no puppet: a co-op client makes each of the host's spawnees from the
/// template of its own kind, and every one of them.
#[test]
fn a_replica_makes_every_spawnee_of_a_multi_spawner_of_its_kind() {
    let (mut host, spawner) = multi_of_three_kinds();
    let (mut client, _) = multi_of_three_kinds();
    assert!(host.trigger_spawner_simple(spawner, &effective()));
    let made = run_for(&mut host, 2.0);
    assert_eq!(made.len(), 6);
    let missed = client.replica_apply(&host.replica_capture());
    assert_eq!(missed, 0);
    assert_eq!(client.puppet_count(), 6);
    let mut kinds = Vec::new();
    for (_, id) in &made {
        let local = client.replica_local_id(id.to_u64());
        let path = |w: &GameplayWorld, e| w.puppet(e).unwrap().params_path.clone();
        assert_eq!(path(&client, local), path(&host, *id));
        kinds.push(path(&host, *id).unwrap());
    }
    kinds.sort();
    kinds.dedup();
    assert_eq!(kinds.len(), 3, "every kind is among the spawnees");
}

/// T08-110: a spawnee whose kind no template of its spawner has is not made from a template of
/// another kind (nor from the multi-spawner's own record); it is counted as missed.
#[test]
fn a_replica_does_not_make_a_spawnee_from_a_template_of_another_kind() {
    let (mut host, spawner) = multi_of_three_kinds();
    let (mut client, _) = multi_of_three_kinds();
    assert!(host.trigger_spawner_simple(spawner, &effective()));
    assert_eq!(run_for(&mut host, 2.0).len(), 6);
    let mut net = host.replica_capture();
    for p in &mut net.puppets {
        p.kind = crate::entities::replica::kind_hash("Content/Nobody.ep");
    }
    assert_eq!(client.replica_apply(&net), 6);
    assert_eq!(client.puppet_count(), 0);
}

#[test]
fn a_cone_launcher_gives_the_spawnee_an_upward_velocity() {
    let mut world = GameplayWorld::new();
    let cone = |n: &str, v: f64| ("SRelativeRandomConeLauncher", n.to_string(), v);
    let members: Vec<RecordMember> = [
        cone("1", 90.0),
        cone("2", 90.0),
        cone("3", 0.0),
        cone("4", 10.0),
        cone("5", 15.0),
    ]
    .into_iter()
    .map(|(o, n, v)| RecordMember::new(o, &n, RecordValue::Float(v)))
    .collect();
    let mut launcher = Record::new(910, "SRelativeRandomConeLauncher");
    launcher.members = members;
    world.set_spawner_objects([(910, launcher)].into());
    let spawner = with_member(
        spawner(100, 200, &Spec::new(2, 2)),
        "SSpawnerEntity",
        "32",
        RecordValue::Ref(Some(910)),
    );
    let report = world.spawn_records(&[spawner, puppet(200)]);
    let id = report.entities[0].1.unwrap();
    assert_eq!(world.spawn_feature_counts().launchers, [1, 0]);
    assert!(world.trigger_spawner_simple(id, &effective()));
    let made = run_for(&mut world, 1.0);
    assert_eq!(made.len(), 2);
    for (_, e) in made {
        let v = world.launch_velocity(e).expect("launched");
        assert!((10.0..=15.0).contains(&v.y) && v.x.abs() < 1e-3 && v.z.abs() < 1e-3);
    }
}

/// T09-250: a launcher throws a flier too: it starts its flight with the launch velocity.
#[test]
fn a_launcher_gives_a_flier_its_starting_velocity() {
    use crate::motion::{Model, Motion};
    let mut world = GameplayWorld::new();
    let members: Vec<RecordMember> = [
        ("1", 90.0),
        ("2", 90.0),
        ("3", 0.0),
        ("4", 12.0),
        ("5", 12.0),
    ]
    .into_iter()
    .map(|(n, v)| RecordMember::new("SRelativeRandomConeLauncher", n, RecordValue::Float(v)))
    .collect();
    let mut launcher = Record::new(910, "SRelativeRandomConeLauncher");
    launcher.members = members;
    world.set_spawner_objects([(910, launcher)].into());
    let params = "content/test/fighter.ep";
    world.resolved_cache.insert(
        (params.to_string(), None),
        super::super::ResolvedPuppet {
            kill_score: 0,
            sniper_multiplier: 1.0,
            enemy_size: 1,
            turn_rate: None,
            gun_accel: None,
            gun_limits: None,
            keep_breath: None,
            attack: crate::entities::EnemyAttackProfile {
                chase_speed: 4.0,
                melee: None,
                shoot: None,
                knockout: None,
            },
            speed_range: None,
            brain: None,
            behavior_failed: false,
            motion: Some(Motion {
                model: Model::Aircraft,
                ..crate::motion::tests::walker()
            }),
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
    let spawner = with_member(
        spawner(100, 200, &Spec::new(1, 1)),
        "SSpawnerEntity",
        "32",
        RecordValue::Ref(Some(910)),
    );
    let template = with_member(
        puppet(200),
        "SPuppetEntity",
        "en_pppPuppetParams",
        RecordValue::File(params.into()),
    );
    let report = world.spawn_records(&[spawner, template]);
    let id = report.entities[0].1.unwrap();
    assert!(world.trigger_spawner_simple(id, &effective()));
    let made = run_for(&mut world, 1.0);
    assert_eq!(made.len(), 1);
    let puppet = world.puppet(made[0].1).unwrap();
    let v = puppet.vigour.velocity();
    assert!((v - Vec3::Y * 12.0).length() < 1e-3, "{v}");
}

#[test]
fn a_death_spawner_makes_its_spawnee_where_the_puppet_died_each_time() {
    let mut world = GameplayWorld::new();
    // Puppet 400 names spawner 100, whose template is puppet 200 (dormant: owned by the spawner).
    let dying = with_member(
        puppet(400),
        "SPuppetEntity",
        "en_henDeathSpawner",
        RecordValue::Ref(Some(100)),
    );
    let template = with_member(
        puppet_with_health(200, 77),
        "SPuppetEntity",
        "30",
        RecordValue::Ref(Some(100)),
    );
    let report = world.spawn_records(&[spawner(100, 200, &Spec::new(1, 1)), template, dying]);
    let dying_id = report.entities[2].1.unwrap();
    assert_eq!(world.puppet_count(), 1, "only the dying puppet is live");
    world.puppet_mut(dying_id).unwrap().alive = false;
    assert_eq!(world.sync_deaths(), 1);
    let live: Vec<_> = world.alive_puppets().collect();
    assert_eq!(live.len(), 1, "the death spawner made its spawnee");
    assert_eq!(live[0].health, 77.0);
    assert_eq!(live[0].position, Vec3::new(1.0, 2.0, 3.0), "where it died");
    // Another enemy that shares the death spawner gets its spawnee too.
    let spawner_id = report.entities[0].1.unwrap();
    assert!(
        world
            .death_spawn(spawner_id, Placement::at(Vec3::ZERO))
            .is_some()
    );
}

#[test]
fn a_death_spawner_of_the_serious_bomb_spawns_once() {
    let mut world = GameplayWorld::new();
    let bomb = Record::new(200, "SSeriousBombItemEntity");
    let report = world.spawn_records(&[spawner(100, 200, &Spec::new(1, 1)), bomb]);
    let spawner_id = report.entities[0].1.unwrap();
    let at = Placement::at(Vec3::ZERO);
    assert!(world.death_spawn(spawner_id, at).is_some());
    assert!(world.death_spawn(spawner_id, at).is_none());
}

#[test]
fn a_spawn_effect_delays_the_spawnee_but_not_its_counting() {
    let mut world = GameplayWorld::new();
    let mut effect = Record::new(920, "CSpawnEffectConfiguration");
    effect.members = vec![
        RecordMember::new(
            "CSpawnEffectConfiguration",
            "sfx_fSpawnDelay",
            RecordValue::Float(0.9),
        ),
        RecordMember::new(
            "CSpawnEffectConfiguration",
            "sfxc_pefEffect",
            RecordValue::File("Effect.fx".into()),
        ),
        RecordMember::new(
            "CSpawnEffectConfiguration",
            "sfxc_pbsSound",
            RecordValue::File("Appear.wav".into()),
        ),
        RecordMember::new(
            "CSpawnEffectConfiguration",
            "sfxc_pgppProjectileParams",
            RecordValue::File("Egg.ep".into()),
        ),
    ];
    world.set_spawner_objects([(920, effect)].into());
    let spawner = with_member(
        spawner(100, 200, &Spec::new(1, 1)),
        "SSpawnerEntity",
        "en_sfcSpawnEffectConfig",
        RecordValue::Ref(Some(920)),
    );
    let report = world.spawn_records(&[spawner, puppet(200)]);
    let id = report.entities[0].1.unwrap();
    assert_eq!(world.spawn_feature_counts().delaying_effects, 1);
    assert!(world.trigger_spawner_simple(id, &effective()));
    let early = run_for(&mut world, 0.5);
    assert!(early.is_empty(), "the effect is still playing");
    // The effect itself is handed to the presentation layer once, at the spawnee's origin.
    let events = world.take_effect_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].effect, "Effect.fx");
    assert_eq!(events[0].stretch, 1.0);
    assert!(world.take_effect_events().is_empty(), "taken once");
    // T06-030: and its sound.
    assert!(
        matches!(
            world.take_world_sounds().as_slice(),
            [crate::world_sounds::WorldSound::Spawned { sound, .. }] if sound == "Appear.wav"
        ),
        "the spawn sound"
    );
    let counts = world.named_event_counts();
    assert_eq!(
        counts.get("OneSpawned"),
        Some(&1),
        "counted when the effect starts"
    );
    assert_eq!(counts.get("AllSpawned"), Some(&1));
    assert_eq!(counts.get("SpawneeAvailable"), None, "not made yet");
    let late = run_for(&mut world, 1.0);
    assert_eq!(late.len(), 1);
    near(late[0].0 - 0.5, 0.9 + hops(3.0) - 0.5);
    assert_eq!(world.named_event_counts().get("SpawneeAvailable"), Some(&1));
    // T06-034: the projectile that carried it bursts as it appears.
    assert!(
        matches!(
            world.take_world_sounds().as_slice(),
            [crate::world_sounds::WorldSound::Delivered { projectile, .. }] if projectile == "Egg.ep"
        ),
        "the carrier's burst"
    );
}

/// T09-791: the first enemy of a fight is counted when its spawn effect begins, and forgotten in the next step
/// because no enemy lives yet: one more than the limit is alive at once, as in the recorded horde of `Demo_0007`.
#[test]
fn the_first_enemy_of_a_fight_does_not_count_towards_the_limit() {
    let mut world = GameplayWorld::new();
    let effect = Record::new(920, "CSpawnEffectConfiguration")
        .member(
            "CSpawnEffectConfiguration",
            "sfx_fSpawnDelay",
            RecordValue::Float(0.02),
        )
        .member(
            "CSpawnEffectConfiguration",
            "sfxc_pefEffect",
            RecordValue::File("Effect.fx".into()),
        );
    world.set_spawner_objects([(920, effect)].into());
    let spawner = with_member(
        spawner(100, 200, &Spec::new(30, 1)),
        "SSpawnerEntity",
        "en_sfcSpawnEffectConfig",
        RecordValue::Ref(Some(920)),
    );
    // The template belongs to the spawner: it is no enemy that lives.
    let template = with_member(
        puppet(200),
        "SPuppetEntity",
        "30",
        RecordValue::Ref(Some(100)),
    );
    let report = world.spawn_records(&[spawner, template]);
    assert_eq!(world.puppet_count(), 0);
    let id = report.entities[0].1.unwrap();
    world.set_enemy_multiplier(2);
    world.set_level_spawn_limit(Some(LevelLimit::Fixed(3)));
    assert!(world.trigger_spawner_simple(id, &effective()));
    // A step of the game: the look over the puppets, then the spawners.
    let play = |world: &mut GameplayWorld, seconds: f64| {
        let until = world.spawner_time() + seconds;
        let mut made = Vec::new();
        while world.spawner_time() < until {
            world.step_music(TICK as f32);
            made.extend(world.think_spawners(TICK as f32));
        }
        made
    };
    let made = play(&mut world, 30.0);
    assert_eq!(made.len(), 4, "the limit is three");
    assert_eq!(world.enemy_lag_factor(), 3.0);
    // From here on one comes for one that goes.
    world.puppet_mut(made[1]).unwrap().alive = false;
    assert_eq!(world.sync_deaths(), 1);
    assert_eq!(play(&mut world, 10.0).len(), 1);
}

/// A world whose one spawner has a configuration that names the carrying projectile `Capsule.ep`
/// (life after a touch 0.5 s), flown by a session.
fn world_with_carrier() -> (GameplayWorld, EntityId) {
    use crate::projectile::{DamageType, Pair, ProjectileClass, SeekParams};
    let mut world = GameplayWorld::new();
    let mut effect = Record::new(920, "CSpawnEffectConfiguration");
    effect.members = vec![
        RecordMember::new(
            "CSpawnEffectConfiguration",
            "sfx_fSpawnDelay",
            RecordValue::Float(0.5),
        ),
        RecordMember::new(
            "CSpawnEffectConfiguration",
            "sfxc_pgppProjectileParams",
            RecordValue::File("Capsule.ep".into()),
        ),
        RecordMember::new(
            "CSpawnEffectConfiguration",
            "sfxc_fProjectileLifeAfterTouch",
            RecordValue::Float(0.5),
        ),
    ];
    world.set_spawner_objects([(920, effect)].into());
    let spawner = with_member(
        spawner(100, 200, &Spec::new(1, 1)),
        "SSpawnerEntity",
        "en_sfcSpawnEffectConfig",
        RecordValue::Ref(Some(920)),
    );
    let report = world.spawn_records(&[spawner, puppet(200)]);
    let id = report.entities[0].1.unwrap();
    world.carrier_classes.insert(
        "Capsule.ep".into(),
        ProjectileClass {
            push: None,
            shot_down: Default::default(),
            piercing: Default::default(),
            body: crate::free_body::Surface::DEFAULT,
            source: crate::combat_fx::ProjectileSource::NONE,
            falls_under_gravity: true,
            mass: 0.0,
            homing: false,
            add_shooter_velocity: false,
            horizontal_launch: false,
            flying_speed: 10.0,
            life_time: 4.0,
            ignore_launcher_period: 0.0,
            dont_explode_period: 0.0,
            explodes_on_first_touch: true,
            explodes_on_puppets: true,
            direct_damage: Pair::flat(0.0),
            area_damage: Pair::flat(0.0),
            damage_hotspot: Pair::flat(0.0),
            damage_falloff: Pair::flat(0.0),
            damage_type: DamageType::Impact,
            range_damage_owner_multiplier: 1.0,
            direct_damage_owner_multiplier: 1.0,
            stop_seeking_distance: 0.0,
            seeking_angular_velocity_deg: 0.0,
            min_power_seeking_ratio: 1.0,
            seek: SeekParams::default(),
        },
    );
    world.set_carriers_flown(true);
    (world, id)
}

/// T09-311: a flown carrier launches after the effect's delay, the spawnee waits for its end and
/// then stands where it ended, turned to the closest player.
#[test]
fn a_carried_spawnee_appears_where_its_projectile_ends() {
    let (mut world, id) = world_with_carrier();
    let player = world.sync_player(0, Vec3::new(10.0, 0.0, 0.0), true, 100.0);
    let _ = player;
    assert!(world.trigger_spawner_simple(id, &effective()));
    let early = run_for(&mut world, 0.4);
    assert!(early.is_empty() && world.take_carrier_launches().is_empty());
    let made = run_for(&mut world, 1.0);
    assert!(made.is_empty(), "nothing is made at the launch");
    let launches = world.take_carrier_launches();
    assert_eq!(launches.len(), 1);
    assert_eq!(launches[0].life_after_touch, 0.5);
    assert_eq!(launches[0].speed, 0.0, "no launcher, no speed");
    assert_eq!(world.named_event_counts().get("OneSpawned"), Some(&1));
    assert_eq!(world.named_event_counts().get("SpawneeAvailable"), None);
    let at = Vec3::new(2.0, 1.0, 3.0);
    let spawnee = world.deliver_carried(launches[0].token, at).unwrap();
    assert_eq!(world.named_event_counts().get("SpawneeAvailable"), Some(&1));
    assert!((x_of(&world, spawnee) - at.x).abs() < 1e-3);
    assert!(
        world.deliver_carried(launches[0].token, at).is_none(),
        "once"
    );
    assert!(
        world.take_world_sounds().is_empty(),
        "the projectile's own burst is heard, not a second one"
    );
}

/// T09-790: the markers of `6_4_alliance_headquarters` lie on its floor to the last bit, and a
/// carrier thrown forwards from one went through the floor: its bull soldier appeared 33 m under
/// the level, where nobody could kill it, and the chapter never ended.
#[test]
fn a_carrier_thrown_from_a_marker_on_the_floor_stays_above_it() {
    let (mut world, id) = world_with_carrier();
    assert!(world.trigger_spawner_simple(id, &effective()));
    let _ = run_for(&mut world, 1.0);
    let launch = world.take_carrier_launches()[0];
    let marker = world.spawner_setups[&id].position;
    // The floor comes out of the mesh's own arithmetic, a hair above the marker.
    let level = marker.y + 1e-4;
    let floor = ground_at(level);
    let mut shots = crate::projectile::ProjectileWorld::new();
    let shot = shots.spawn(crate::projectile::ProjectileSpawn {
        class: launch.class,
        position: crate::projectile::clear_of_floor(&floor, launch.position, launch.rise),
        direction: Vec3::NEG_Z,
        launch_velocity: Some(10.0),
        shooter_velocity: Vec3::ZERO,
        fire_power: 1.0,
        owner: crate::projectile::TargetId(1),
        damage_multiplier: 1.0,
        homing_target: None,
        max_bounces: 3,
    });
    shots.set_life_after_touch(shot, 1.5);
    shots.set_delivery(shot, launch.token);
    for _ in 0..300 {
        let _ = shots.step(1.0 / 60.0, &floor, Vec3::Y * -30.0, &[]);
    }
    let ended = shots.take_deliveries();
    assert_eq!(ended.len(), 1);
    assert!(
        ended[0].1.y >= level,
        "from {marker} it ended at {}",
        ended[0].1
    );
}

/// T09-797: a carrier starts where its own shape clears the marker it lies on, however it is turned,
/// and flies as the ball that fits in it.
#[test]
fn a_carrier_starts_and_flies_by_its_own_body() {
    use crate::hull::Hull;
    let body = |radius: f32, bottom: f32, top: f32| Hull {
        radius,
        bottom,
        top,
        reach: radius,
    };
    let capsule = body(0.25, -0.5, 0.5);
    let upright = Quat::IDENTITY;
    let on_its_side = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
    let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
    assert!(near(depth_below(&capsule, upright), 0.5));
    assert!(near(depth_below(&capsule, on_its_side), 0.25));
    // An egg whose origin is its lowest point has nothing below it.
    let egg = body(0.8, 0.0, 2.2);
    assert!(near(depth_below(&egg, upright), 0.0));

    let launched = |body: Option<Hull>| {
        let (mut world, id) = world_with_carrier();
        if let Some(body) = body {
            world.carrier_bodies.insert("Capsule.ep".into(), body);
        }
        assert!(world.trigger_spawner_simple(id, &effective()));
        let _ = run_for(&mut world, 1.0);
        let launch = world.take_carrier_launches()[0];
        let marker = world.spawner_setups[&id].position;
        assert_eq!(launch.position, marker, "where the marker is");
        (launch.rise, launch.ball)
    };
    let (up, ball) = launched(Some(capsule));
    assert!(near(up, 0.5) && near(ball, 0.25), "{up} {ball}");
    // No less than the ball of every other projectile, and that one without a readable model.
    let least = crate::projectile::PROBE_RADIUS;
    for (up, ball) in [launched(Some(egg)), launched(None)] {
        assert!(near(up, least) && near(ball, least), "{up} {ball}");
    }
}

/// T09-311: a carrier that never reports its end does not lose the spawnee.
#[test]
fn a_carried_spawnee_of_a_lost_projectile_appears_after_its_life_time() {
    let (mut world, id) = world_with_carrier();
    assert!(world.trigger_spawner_simple(id, &effective()));
    let _ = run_for(&mut world, 1.0);
    assert_eq!(world.take_carrier_launches().len(), 1);
    assert_eq!(run_for(&mut world, 3.0).len(), 0);
    assert_eq!(run_for(&mut world, 3.0).len(), 1);
}

#[test]
fn a_spawn_effect_faces_the_launch_velocity_or_the_origin() {
    let up = effect_facing(Vec3::Y * 3.0, Quat::IDENTITY);
    assert!((up * Vec3::NEG_Z - Vec3::Y).length() < 1e-4, "straight up");
    let east = effect_facing(Vec3::X, Quat::IDENTITY);
    assert!((east * Vec3::NEG_Z - Vec3::X).length() < 1e-4);
    let turned = Quat::from_rotation_y(1.0);
    let still = effect_facing(Vec3::ZERO, turned);
    assert!(
        (still * Vec3::NEG_Z - turned * Vec3::NEG_Z).length() < 1e-4,
        "the origin's own forward"
    );
}

// ---- T09-115: what a spawner made falls, flies and lands ------------------------------------

/// A floor 200 m across at height 0.
fn ground() -> ss2_physics::query::QueryWorld {
    ground_at(0.0)
}

/// A floor 200 m across at height `y`.
fn ground_at(y: f32) -> ss2_physics::query::QueryWorld {
    let corner = |x: f32, z: f32| Vec3::new(x, y, z);
    let corners = [
        corner(-100.0, -100.0),
        corner(-100.0, 100.0),
        corner(100.0, 100.0),
        corner(100.0, -100.0),
    ];
    let mesh = ss2_physics::spatial::TriMesh::new(&corners, &[0, 1, 2, 0, 2, 3]).unwrap();
    let mut world = ss2_physics::query::QueryWorld::new();
    world
        .set_static(mesh, vec![ss2_physics::query::PhysMaterialId::default(); 2])
        .unwrap();
    world
}

const FRAME: f32 = 1.0 / 60.0;

/// A cone launcher straight up at 12 m/s.
fn straight_up() -> (u32, Record) {
    let members: Vec<RecordMember> = [
        ("1", 90.0),
        ("2", 90.0),
        ("3", 0.0),
        ("4", 12.0),
        ("5", 12.0),
    ]
    .into_iter()
    .map(|(n, v)| RecordMember::new("SRelativeRandomConeLauncher", n, RecordValue::Float(v)))
    .collect();
    let mut launcher = Record::new(910, "SRelativeRandomConeLauncher");
    launcher.members = members;
    (910, launcher)
}

fn health_item(id: u32, at: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "SHealthItemMEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Health".into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
}

/// A spawner at (5, `height`, 0) of `template` with the extra members.
fn raised_spawner(height: f32, template: u32, extra: &[(&str, RecordValue)]) -> Record {
    let mut r = spawner(100, template, &Spec::new(1, 1));
    r.placement = Some(Transform::from_translation([5.0, height, 0.0]));
    for (name, value) in extra {
        r = with_member(r, "SSpawnerEntity", name, value.clone());
    }
    r
}

#[test]
fn a_spawned_item_is_thrown_and_lands() {
    let mut world = GameplayWorld::new();
    world.set_spawner_objects([straight_up()].into());
    let report = world.spawn_records(&[
        raised_spawner(0.0, 201, &[("32", RecordValue::Ref(Some(910)))]),
        health_item(201, [5.0, 0.0, 0.0]).member(
            "SBaseItemEntity",
            "30",
            RecordValue::Ref(Some(100)),
        ),
    ]);
    let id = report.entities[0].1.unwrap();
    assert_eq!(world.item_count(), 0, "the template is dormant");
    let item = world.trigger_spawner_spawn_one(id).expect("an item");
    let floor = ground();
    let height = |world: &GameplayWorld| {
        let i = world.alive_items().find(|i| i.entity == item).unwrap();
        assert!(
            (i.model_transform.w_axis.truncate() - i.position).length() < 1e-4,
            "the drawn model and the pickup hull go with the item"
        );
        i.position.y
    };
    let mut top = 0.0_f32;
    let revision = world.items_revision();
    for _ in 0..120 {
        world.step_items(&floor, FRAME);
        top = top.max(height(&world));
    }
    // 12^2 / (2 * 30) = 2.4 m up.
    assert!((top - 2.4).abs() < 0.1, "{top}");
    assert!(height(&world).abs() < 0.02, "{}", height(&world));
    assert!(world.items_revision() > revision);
    assert_eq!(world.moving_item_count(), 0);
}

#[test]
fn a_spawned_puppet_is_thrown_stays_targetable_and_lands() {
    let mut world = GameplayWorld::new();
    world.set_spawner_objects([straight_up()].into());
    let report = world.spawn_records(&[
        raised_spawner(0.0, 200, &[("32", RecordValue::Ref(Some(910)))]),
        with_member(
            puppet(200),
            "SPuppetEntity",
            "30",
            RecordValue::Ref(Some(100)),
        ),
    ]);
    let id = report.entities[0].1.unwrap();
    let made = world.trigger_spawner_spawn_one(id).expect("a puppet");
    assert!(world.is_in_flight(made));
    let floor = ground();
    let y = |world: &GameplayWorld| world.puppet(made).expect("live").position.y;
    let mut top = 0.0_f32;
    let mut frames = 0;
    while world.is_in_flight(made) && frames < 120 {
        world.step_flights(&floor, FRAME);
        top = top.max(y(&world));
        frames += 1;
        if frames == 20 {
            // In the air it is as present as ever: drawn, hit and thinking.
            assert!(y(&world) > 1.5);
            assert!(world.colliders().iter().any(|c| c.position.y > 1.5));
        }
    }
    assert!((top - 2.4).abs() < 0.1, "{top}");
    // 2 * 12 / 30 = 0.8 s of flight.
    assert!((45..=51).contains(&frames), "{frames}");
    assert!(y(&world).abs() < 0.05, "{}", y(&world));
}

/// T09-235 (found in `1_8_bossarena`): a thrown puppet has one mover a tick, its arc. Its legs
/// walked it over the ground below in `think_ai` and the arc put it back in `step_flights`, metres
/// away, every tick.
#[test]
fn a_thrown_puppet_is_moved_by_its_arc_only() {
    let mut world = GameplayWorld::new();
    world.set_spawner_objects([straight_up()].into());
    let report = world.spawn_records(&[
        raised_spawner(0.0, 200, &[("32", RecordValue::Ref(Some(910)))]),
        with_member(
            puppet(200),
            "SPuppetEntity",
            "30",
            RecordValue::Ref(Some(100)),
        ),
    ]);
    let id = report.entities[0].1.unwrap();
    let made = world.trigger_spawner_spawn_one(id).expect("a puppet");
    let floor = ground();
    let at = |world: &GameplayWorld| world.puppet(made).expect("live").position;
    let player = [Vec3::new(6.0, 1.7, 0.0)];
    let profile = crate::ai::AiProfile::default();
    let mut frames = 0;
    while world.is_in_flight(made) && frames < 120 {
        let before = at(&world);
        let _ = world.think_ai(&floor, &player, &profile, FRAME);
        assert_eq!(
            at(&world),
            before,
            "frame {frames}: its legs moved it in the air"
        );
        world.step_flights(&floor, FRAME);
        frames += 1;
    }
    assert!((45..=51).contains(&frames), "{frames}");
    assert!(at(&world).y.abs() < 0.05, "{}", at(&world).y);
}

/// T09-252: a walking puppet's body has no friction and no bounce, so a wall it is thrown
/// against takes its speed towards the wall and nothing else.
#[test]
fn a_thrown_walker_neither_bounces_off_a_wall_nor_drags_on_it() {
    let mut world = GameplayWorld::new();
    world.set_spawner_objects([straight_up()].into());
    let report = world.spawn_records(&[
        raised_spawner(0.0, 200, &[("32", RecordValue::Ref(Some(910)))]),
        with_member(
            puppet(200),
            "SPuppetEntity",
            "30",
            RecordValue::Ref(Some(100)),
        ),
    ]);
    let id = report.entities[0].1.unwrap();
    let made = world.trigger_spawner_spawn_one(id).expect("a puppet");
    let x = world.puppet(made).unwrap().position.x;
    world.launch_puppet(made, Vec3::new(12.0, 12.0, 0.0), false);
    let wall = Vec3::X * (x + 2.0);
    let mesh = ss2_physics::spatial::TriMesh::new(
        &[
            wall + Vec3::new(0.0, -20.0, -20.0),
            wall + Vec3::new(0.0, 20.0, -20.0),
            wall + Vec3::new(0.0, 20.0, 20.0),
            wall + Vec3::new(0.0, -20.0, 20.0),
        ],
        &[0, 2, 1, 0, 3, 2],
    )
    .unwrap();
    let mut physics = ss2_physics::query::QueryWorld::new();
    physics
        .set_static(mesh, vec![Default::default(); 2])
        .unwrap();
    // 24 ticks: it meets the wall after some 8.
    for _ in 0..24 {
        world.step_flights(&physics, FRAME);
    }
    let v = world.flight_velocity(made).expect("still in the air");
    assert!(v.x.abs() < 1e-3, "no bounce: {v}");
    assert!((v.y - (12.0 - 30.0 * 24.0 * FRAME)).abs() < 0.1, "{v}");
}

#[test]
fn an_auto_fall_spawner_puts_its_spawnee_on_the_ground_at_once() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[
        raised_spawner(9.0, 200, &[("70", RecordValue::Int(1))]),
        with_member(
            puppet(200),
            "SPuppetEntity",
            "30",
            RecordValue::Ref(Some(100)),
        ),
    ]);
    let id = report.entities[0].1.unwrap();
    let made = world.trigger_spawner_spawn_one(id).expect("a puppet");
    assert!((world.puppet(made).unwrap().position.y - 9.0).abs() < 1e-3);
    world.step_flights(&ground(), FRAME);
    assert!(world.puppet(made).unwrap().position.y.abs() < 1e-3);
    assert!(!world.is_in_flight(made));
}

#[test]
fn a_touched_item_that_is_not_needed_says_so_without_being_counted() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[
        raised_spawner(0.0, 201, &[]),
        health_item(201, [5.0, 0.0, 0.0]).member(
            "SBaseItemEntity",
            "30",
            RecordValue::Ref(Some(100)),
        ),
    ]);
    let id = report.entities[0].1.unwrap();
    let item = world.trigger_spawner_spawn_one(id).expect("an item");
    let player = crate::player_hull::PlayerHull::standing(Vec3::new(5.0, 0.0, 0.0));
    let mut vitals = crate::player::PlayerVitals::spawn(100.0, 0.0);
    vitals.heal(1_000.0);
    let mut pickups = crate::items::PlayerPickups::new();
    let named = |world: &GameplayWorld, name: &str| {
        world.named_event_counts().get(name).copied().unwrap_or(0)
    };
    // Touching twice within a step of the level's time says it once.
    for _ in 0..2 {
        assert!(
            world
                .collect_pickups(&player, &mut vitals, &mut pickups, None)
                .is_empty()
        );
    }
    assert_eq!(
        (named(&world, "Picked"), named(&world, "OnePicked")),
        (1, 1)
    );
    assert_eq!(named(&world, "AllPicked"), 0, "nothing is counted");
    // Still touching a step later: again.
    world.think_spawners(0.05);
    world.collect_pickups(&player, &mut vitals, &mut pickups, None);
    assert_eq!(named(&world, "Picked"), 2);
    assert!(world.alive_items().any(|i| i.entity == item));
    // Needed: taken, with the item's own `Picked` and the spawner's counted events.
    let mut hurt = crate::player::PlayerVitals::spawn(40.0, 0.0);
    assert_eq!(
        world
            .collect_pickups(&player, &mut hurt, &mut pickups, None)
            .len(),
        1
    );
    // (A spawner no script started counts the pick too: its one item is all it has.)
    assert_eq!(
        (named(&world, "Picked"), named(&world, "OnePicked")),
        (3, 3)
    );
    assert_eq!(named(&world, "AllPicked"), 1);
}

/// A spawner with an (empty) inline spawn effect configuration and a second puppet to be its
/// source, standing at (1, 2, 3).
fn world_with_source() -> (GameplayWorld, EntityId, EntityId) {
    let mut world = GameplayWorld::new();
    world.set_spawner_objects([(300, object(300, "CSpawnEffectConfiguration", &[]))].into());
    let spawner = with_member(
        spawner(100, 200, &Spec::new(2, 2)),
        "SSpawnerEntity",
        "en_sfcSpawnEffectConfig",
        RecordValue::Ref(Some(300)),
    );
    let report = world.spawn_records(&[spawner, puppet(200), puppet(201)]);
    let id = |i: usize| report.entities[i].1.expect("spawned");
    (world, id(0), id(2))
}

#[test]
fn a_spawnee_leaves_the_spawn_source_a_script_named() {
    let (mut world, id, source) = world_with_source();
    world.set_spawn_source(id, Some(source));
    assert!(world.trigger_spawner_simple(id, &effective()));
    let made = run_for(&mut world, 1.0);
    assert_eq!(made.len(), 2);
    for (_, spawnee) in made {
        // The source's place (its model has no attachment here), not the spawner's (5, 0, 0).
        assert!((x_of(&world, spawnee) - 1.0).abs() < 1e-3);
        assert!(world.is_in_flight(spawnee), "it falls from where it left");
    }
}

#[test]
fn a_spawner_whose_source_died_counts_the_rest_as_killed_and_stops() {
    let (mut world, id, source) = world_with_source();
    world.set_spawn_source(id, Some(source));
    world.puppets.get_mut(&source).unwrap().alive = false;
    assert!(world.trigger_spawner_simple(id, &effective()));
    assert!(run_for(&mut world, 1.0).is_empty());
    assert_eq!(world.named_event_counts().get("AllKilled"), Some(&1));
    assert_eq!(world.running_spawner_count(), 0);
}

/// T09-114: the source dies while the spawner waits for its next spawn.
#[test]
fn a_spawner_hears_of_its_source_s_death_at_once() {
    let mut world = GameplayWorld::new();
    world.set_spawner_objects([(300, object(300, "CSpawnEffectConfiguration", &[]))].into());
    let slow = Spec {
        single: 20.0,
        ..Spec::new(3, 3)
    };
    let slow = with_member(
        spawner(100, 200, &slow),
        "SSpawnerEntity",
        "en_sfcSpawnEffectConfig",
        RecordValue::Ref(Some(300)),
    );
    let report = world.spawn_records(&[slow, puppet(200), puppet(201)]);
    let (id, source) = (report.entities[0].1.unwrap(), report.entities[2].1.unwrap());
    world.set_spawn_source(id, Some(source));
    assert!(world.trigger_spawner_simple(id, &effective()));
    let made = run_for(&mut world, 1.0);
    assert!(made.len() < 3, "it still has some to make");
    assert_eq!(world.running_spawner_count(), 1);
    world.puppets.get_mut(&source).unwrap().alive = false;
    assert!(run_for(&mut world, 0.1).is_empty());
    assert_eq!(world.running_spawner_count(), 0);
    assert!(run_for(&mut world, 60.0).is_empty(), "nothing comes later");
    for (_, spawnee) in made {
        world.credit_spawnee_death(spawnee);
    }
    assert_eq!(world.named_event_counts().get("AllKilled"), Some(&1));
}

/// T09-855: as in play, where the dead source is taken off the roster before the spawners think again.
#[test]
fn a_spawner_hears_of_a_source_that_is_already_off_the_roster() {
    let mut world = GameplayWorld::new();
    world.set_spawner_objects([(300, object(300, "CSpawnEffectConfiguration", &[]))].into());
    let slow = Spec {
        single: 20.0,
        ..Spec::new(3, 3)
    };
    let slow = with_member(
        spawner(100, 200, &slow),
        "SSpawnerEntity",
        "en_sfcSpawnEffectConfig",
        RecordValue::Ref(Some(300)),
    );
    let report = world.spawn_records(&[slow, puppet(200), puppet(201)]);
    let (id, source) = (report.entities[0].1.unwrap(), report.entities[2].1.unwrap());
    world.set_spawn_source(id, Some(source));
    assert!(world.trigger_spawner_simple(id, &effective()));
    let made = run_for(&mut world, 1.0);
    world.puppets.get_mut(&source).unwrap().alive = false;
    world.sync_deaths();
    assert!(run_for(&mut world, 60.0).is_empty(), "nothing comes later");
    for (_, spawnee) in made {
        world.credit_spawnee_death(spawnee);
    }
    assert_eq!(world.named_event_counts().get("AllKilled"), Some(&1));
}

/// T09-855: the crate of `3_2` is no puppet and is not used (T09-114): breaking it does not end its spawner.
#[test]
fn a_source_that_is_no_puppet_does_not_end_its_spawner_when_it_goes() {
    let mut world = GameplayWorld::new();
    world.set_spawner_objects([(300, object(300, "CSpawnEffectConfiguration", &[]))].into());
    let slow = Spec {
        single: 2.0,
        ..Spec::new(3, 3)
    };
    let slow = with_member(
        spawner(100, 200, &slow),
        "SSpawnerEntity",
        "en_sfcSpawnEffectConfig",
        RecordValue::Ref(Some(300)),
    );
    let report = world.spawn_records(&[slow, puppet(200), object(201, "CModelHolderEntity", &[])]);
    let (id, source) = (report.entities[0].1.unwrap(), report.entities[2].1.unwrap());
    world.set_spawn_source(id, Some(source));
    assert!(world.trigger_spawner_simple(id, &effective()));
    let before = run_for(&mut world, 1.0).len();
    world.model.destroy(source).expect("it was there");
    world.model.flush_destroyed();
    world.sync_deaths();
    assert_eq!(before + run_for(&mut world, 60.0).len(), 3);
}

const SOURCE_PARAMS: &str = "content/test/source.ep";

/// The `Spawn` clip of a source, `seconds` long, with a release event at each of `releases`.
fn source_clips(seconds: f32, releases: &[f32]) -> Arc<ModelClips> {
    let mut clip = Clip::plain("Spawn", seconds);
    clip.blasts = releases
        .iter()
        .map(|&at| BlastEvent {
            first_pass_only: false,
            kind: BlastKind::ReleaseSpawnee,
            id: "Egg".into(),
            seconds: at,
            period: 0.0,
            places: Vec::new(),
        })
        .collect();
    Arc::new(ModelClips::with_full_clips([clip]))
}

/// `spawners` spawners of `total` spawnees each, whose configuration names the source's `Spawn`
/// animation, and a source whose model has `clips`, all given to it.
fn animated_source(
    spawners: u32,
    total: i64,
    clips: Arc<ModelClips>,
) -> (GameplayWorld, Vec<EntityId>, EntityId) {
    stopping_source(spawners, total, clips, 0.0, false)
}

/// [`animated_source`] whose configuration has a stop chance and may match the throw direction,
/// its spawners with a launcher that throws level, straight ahead of the spawner.
fn stopping_source(
    spawners: u32,
    total: i64,
    clips: Arc<ModelClips>,
    stop_chance: f64,
    matches_throw: bool,
) -> (GameplayWorld, Vec<EntityId>, EntityId) {
    let mut world = GameplayWorld::new();
    let member = |name: &'static str, value| ("CSpawnEffectConfiguration", name, value);
    let config = object(
        300,
        "CSpawnEffectConfiguration",
        &[
            member(
                "sfxc_idSpawnSourceAnimation",
                RecordValue::Text("Spawn".into()),
            ),
            member(
                "sfxc_fSpawnSourceStopChance",
                RecordValue::Float(stop_chance),
            ),
            member(
                "sfxc_bShouldMatchThrowDir",
                RecordValue::Int(i64::from(matches_throw)),
            ),
        ],
    );
    let mut launcher = Record::new(910, "SRelativeRandomConeLauncher");
    launcher.members = [("4", 10.0), ("5", 10.0)]
        .into_iter()
        .map(|(n, v)| RecordMember::new("SRelativeRandomConeLauncher", n, RecordValue::Float(v)))
        .collect();
    world.set_spawner_objects([(300, config), (910, launcher)].into());
    let source = puppet(201).member(
        "SPuppetEntity",
        "en_pppPuppetParams",
        RecordValue::File(SOURCE_PARAMS.into()),
    );
    let mut records = vec![puppet(200), source];
    records.extend((0..spawners).map(|n| {
        let spawner = with_member(
            spawner(100 + n, 200, &Spec::new(total, total)),
            "SSpawnerEntity",
            "en_sfcSpawnEffectConfig",
            RecordValue::Ref(Some(300)),
        );
        with_member(spawner, "SSpawnerEntity", "32", RecordValue::Ref(Some(910)))
    }));
    let report = world.spawn_records(&records);
    let id = |i: usize| report.entities[i].1.expect("spawned");
    let source = id(1);
    let ids: Vec<EntityId> = (0..spawners as usize).map(|n| id(2 + n)).collect();
    world.set_puppet_model_clips(SOURCE_PARAMS, clips, 0.2);
    for &spawner in &ids {
        world.set_spawn_source(spawner, Some(source));
        assert!(world.trigger_spawner_simple(spawner, &effective()));
    }
    (world, ids, source)
}

fn playing(world: &GameplayWorld, source: EntityId) -> bool {
    world
        .spawn_source_runs
        .get(&source)
        .is_some_and(SourceRun::is_playing)
}

/// T09-114: the spawnee leaves at the release event of the source's clip, and the source is free
/// again when the clip ends.
#[test]
fn a_source_with_a_spawn_animation_releases_at_its_event() {
    let (mut world, _, source) = animated_source(1, 1, source_clips(2.0, &[1.0]));
    assert!(run_for(&mut world, 0.9).is_empty(), "not before the event");
    assert!(playing(&world, source));
    assert_eq!(world.macro_animations(source).len(), 1, "it plays the clip");
    assert_eq!(run_for(&mut world, 0.3).len(), 1);
    assert!(playing(&world, source), "until the clip ends");
    run_for(&mut world, 1.0);
    assert!(!playing(&world, source));
    assert_eq!(world.running_spawner_count(), 0);
    assert_eq!(world.named_event_counts().get("AllSpawned"), Some(&1));
}

/// A request made while the clip plays is served by its next event; one that finds no event left
/// is served by the next play.
#[test]
fn a_later_request_is_served_by_the_next_event_or_the_next_play() {
    let (mut world, _, source) = animated_source(1, 3, source_clips(2.0, &[0.5, 1.0]));
    let made = run_for(&mut world, 1.3);
    assert_eq!(made.len(), 2, "both events of one play");
    assert!(made[1].0 - made[0].0 > 0.4);
    let made = run_for(&mut world, 1.0);
    assert!(
        made.is_empty(),
        "the third waits for the next play: {made:?}"
    );
    assert_eq!(run_for(&mut world, 1.0).len(), 1);
    run_for(&mut world, 3.0);
    assert!(!playing(&world, source));
    assert_eq!(world.named_event_counts().get("AllSpawned"), Some(&1));
}

#[test]
fn a_clip_without_a_release_event_releases_when_it_ends() {
    let (mut world, _, _) = animated_source(1, 2, source_clips(1.0, &[]));
    assert!(run_for(&mut world, 0.9).is_empty());
    assert_eq!(run_for(&mut world, 0.3).len(), 1);
    assert_eq!(
        run_for(&mut world, 1.2).len(),
        1,
        "no spawner waits for ever"
    );
    assert_eq!(world.running_spawner_count(), 0);
}

#[test]
fn two_spawners_of_one_source_are_both_served() {
    let (mut world, _, _) = animated_source(2, 1, source_clips(1.0, &[0.5]));
    assert_eq!(run_for(&mut world, 3.0).len(), 2);
    assert_eq!(world.running_spawner_count(), 0);
}

#[test]
fn a_source_that_dies_or_is_deleted_in_its_animation_ends_the_spawner_s_run() {
    for delete in [false, true] {
        let (mut world, _, source) = animated_source(1, 2, source_clips(2.0, &[1.0]));
        assert!(run_for(&mut world, 0.5).is_empty());
        if delete {
            world.puppets.remove(&source);
        } else {
            world.puppets.get_mut(&source).unwrap().alive = false;
        }
        assert!(run_for(&mut world, 5.0).is_empty(), "delete {delete}");
        assert_eq!(world.running_spawner_count(), 0, "delete {delete}");
        assert_eq!(world.named_event_counts().get("AllKilled"), Some(&1));
        assert!(world.spawn_source_runs.is_empty());
    }
}

/// Given no source in the middle of the wait, the spawner makes its spawnees itself.
#[test]
fn a_spawner_that_loses_its_source_by_script_does_not_wait_for_it() {
    let (mut world, ids, _) = animated_source(1, 1, source_clips(2.0, &[1.0]));
    assert!(run_for(&mut world, 0.5).is_empty());
    world.set_spawn_source(ids[0], None);
    let made = run_for(&mut world, 0.3);
    assert_eq!(made.len(), 1);
    assert!(
        (x_of(&world, made[0].1) - 5.0).abs() < 1e-3,
        "at its own place"
    );
}

#[test]
fn a_game_saved_in_a_spawn_animation_loads_and_releases() {
    let (mut world, _, source) = animated_source(1, 1, source_clips(2.0, &[1.0]));
    assert!(run_for(&mut world, 0.5).is_empty());
    let bytes = rmp_serde::to_vec_named(&world).expect("encodes");
    let mut loaded: GameplayWorld = rmp_serde::from_slice(&bytes).expect("decodes");
    loaded.adopt_level_data(&world);
    assert!(playing(&loaded, source));
    assert!(run_for(&mut loaded, 0.4).is_empty());
    assert_eq!(run_for(&mut loaded, 0.3).len(), 1);
}

/// The source's brain is held while the clip plays and resumes after it.
#[test]
fn a_source_stands_while_its_spawn_animation_plays() {
    let (mut world, _, source) = stopping_source(1, 1, source_clips(2.0, &[1.0]), 1.0, false);
    let physics = QueryWorld::new();
    let player = [Vec3::new(30.0, 2.0, 3.0)];
    let think = |world: &mut GameplayWorld, ticks: usize| {
        for _ in 0..ticks {
            world.think_spawners(TICK as f32);
            let _ = world.think_ai(&physics, &player, &AiProfile::default(), TICK as f32);
        }
        world.puppets[&source].position.x
    };
    let ticks = (1.0 / TICK) as usize;
    let start = think(&mut world, ticks / 4);
    assert!(playing(&world, source));
    let held = think(&mut world, ticks);
    assert!((held - start).abs() < 1e-3, "held: {start} then {held}");
    let resumed = think(&mut world, 4 * ticks);
    assert!(resumed - start > 0.5, "it goes on to the player: {resumed}");
}

/// T09-114: the source a level stores with the spawner (`en_henSpawnSource`) is used without any
/// script, unless its configuration names no spawn animation.
#[test]
fn a_spawn_source_stored_with_the_spawner_is_used_when_it_has_an_animation() {
    for (animation, x) in [(Some("Spawn"), 1.0), (None, 5.0)] {
        let mut world = GameplayWorld::new();
        let members: Vec<_> = animation
            .map(|name| {
                (
                    "CSpawnEffectConfiguration",
                    "sfxc_idSpawnSourceAnimation",
                    RecordValue::Text(name.into()),
                )
            })
            .into_iter()
            .collect();
        world.set_spawner_objects(
            [(300, object(300, "CSpawnEffectConfiguration", &members))].into(),
        );
        let stored = with_member(
            with_member(
                spawner(100, 200, &Spec::new(1, 1)),
                "SSpawnerEntity",
                "en_sfcSpawnEffectConfig",
                RecordValue::Ref(Some(300)),
            ),
            "SSpawnerEntity",
            "31",
            RecordValue::Ref(Some(201)),
        );
        let report = world.spawn_records(&[stored, puppet(200), puppet(201)]);
        assert!(world.trigger_spawner_simple(report.entities[0].1.unwrap(), &effective()));
        let made = run_for(&mut world, 1.0);
        assert_eq!(made.len(), 1);
        // The source's place (1, 2, 3), or the spawner's own (5, 0, 0).
        assert!((x_of(&world, made[0].1) - x).abs() < 1e-3, "{animation:?}");
    }
}

/// T03-047: the app reads these weapons as the level starts, so a spawner's must be among them.
#[test]
fn the_level_s_weapons_are_those_lying_in_it_and_those_its_spawners_make() {
    let weapon = |id: u32, class: &str| {
        Record {
            placement: Some(Transform::from_translation([0.0, 0.0, 0.0])),
            ..Record::new(id, class)
        }
        .member("CEntity", "1", RecordValue::Int(id.into()))
    };
    let mut world = GameplayWorld::new();
    world.spawn_records(&[
        raised_spawner(0.0, 201, &[]),
        weapon(201, "SAutoShotgunItemEntity").member(
            "SBaseItemEntity",
            "30",
            RecordValue::Ref(Some(100)),
        ),
        weapon(202, "SRocketLauncherItemEntity"),
        health_item(203, [1.0, 0.0, 0.0]),
    ]);
    let mut found = world.level_weapons();
    found.sort_unstable();
    // The shotgun (2) is only a template; the rocket launcher (6) lies there.
    assert_eq!(found, [2, 6]);
}

/// T03-099: the app loads these behind the loading screen, so what a spawner makes must be among them.
#[test]
fn the_items_spawners_make_are_among_the_models_to_load() {
    let item = |id: u32, model: &str| {
        health_item(id, [1.0, 0.0, 0.0]).member(
            "SBaseItemEntity",
            "en_strBodyPath",
            RecordValue::File(model.into()),
        )
    };
    let of_100 = |r: Record| r.member("SBaseItemEntity", "30", RecordValue::Ref(Some(100)));
    let mut world = GameplayWorld::new();
    world.spawn_records(&[
        raised_spawner(0.0, 201, &[]),
        of_100(item(201, "made.mdl")),
        item(202, "lying.mdl"),
    ]);
    assert_eq!(world.item_count(), 1, "the template is dormant");
    let items = ["lying.mdl".to_string(), "made.mdl".to_string()];
    assert_eq!(world.flying_models().items, items.into());
}

#[test]
fn the_kills_total_counts_placed_enemies_and_what_the_spawners_will_make() {
    let mut world = GameplayWorld::new();
    // A spawner of 3 with its dormant template, and one live evil puppet placed by itself.
    let template = puppet(200).member("SPuppetEntity", "30", RecordValue::Ref(Some(100)));
    world.spawn_records(&[spawner(100, 200, &Spec::new(3, 1)), template, puppet(300)]);
    assert_eq!(world.kills_total(), 1 + 3);
}

#[test]
fn a_multi_spawner_of_the_evil_limit_type_is_in_the_kills_total() {
    let mut world = GameplayWorld::new();
    // A multi-spawner's owner record is no puppet: it names the template list and has no
    // alignment. Evil limit type: counted by what it will make; a misc one is not.
    let multi = Record::new(300, "SMultiSpawnerEntity")
        .member("SMultiSpawnerProperties", "2", RecordValue::Ref(Some(950)))
        .member("SMultiSpawnerProperties", "3", RecordValue::Int(0))
        .member("SMultiSpawnerProperties", "4", RecordValue::Float(0.5));
    let mut misc = Spec::new(7, 1);
    misc.limit_type = 4;
    world.spawn_records(&[
        spawner(100, 300, &Spec::new(5, 1)),
        spawner(101, 300, &misc),
        multi,
    ]);
    assert_eq!(world.kills_total(), 5);
}

/// T09-937: a death spawner counts with what carries it, one for each, and not by itself.
#[test]
fn the_kills_total_counts_a_death_spawner_once_for_each_that_carries_it() {
    let carrying = |id: u32, spawner: u32| {
        puppet(id).member(
            "SPuppetEntity",
            "en_henDeathSpawner",
            RecordValue::Ref(Some(spawner)),
        )
    };
    let made_by =
        |r: Record, spawner: u32| r.member("SPuppetEntity", "30", RecordValue::Ref(Some(spawner)));
    let mut world = GameplayWorld::new();
    world.spawn_records(&[
        // Five that each leave two behind, one that is placed and does too.
        spawner(100, 200, &Spec::new(5, 1)),
        made_by(carrying(200, 101), 100),
        spawner(101, 201, &Spec::new(2, 2)),
        made_by(puppet(201), 101),
        carrying(300, 101),
    ]);
    assert_eq!(world.kills_total(), 5 + 5 + 1 + 1);
}

/// A markers formation (object 900) whose one marker is record 2, a child of the mover, record 1.
fn marker_records() -> ([Record; 2], (u32, Record)) {
    let mover = Record {
        placement: Some(Transform::IDENTITY),
        ..Record::new(1, "SAnimatedMoverEntity")
    };
    let marker = Record {
        parent: Some(1),
        placement: Some(Transform::from_translation([2.0, 0.0, 0.0])),
        ..Record::new(2, "CFormationMarkerEntity")
    };
    let item = RecordValue::Struct(vec![
        RecordMember::new("CWeightedFormationMarkers", "1", RecordValue::Ref(Some(2))),
        RecordMember::new("CWeightedFormationMarkers", "3", RecordValue::Int(1)),
    ]);
    let list = RecordValue::Struct(vec![RecordMember::new(
        "CWeightedFormationMarkers",
        "1",
        RecordValue::List(vec![item]),
    )]);
    let formation = object(
        900,
        "CMarkersFormation",
        &[("CMarkersFormation", "1", list)],
    );
    ([mover, marker], (900, formation))
}

/// T09-691: where the one spawnee of a spawner with a markers formation appears when the mover its
/// marker hangs under is at x = `mover_x`.
fn spawnee_x_with_the_mover_at(mover_x: f32) -> f32 {
    let (records, formation) = marker_records();
    let mut world = GameplayWorld::new();
    world.set_spawner_objects([formation].into());
    let spawner = with_member(
        spawner(100, 200, &Spec::new(1, 1)),
        "SSpawnerEntity",
        "54",
        RecordValue::Ref(Some(900)),
    );
    let mut all = records.to_vec();
    all.extend([spawner, puppet(200)]);
    let report = world.spawn_records(&all);
    let mover = report.entities[0].1.expect("the mover is spawned");
    let spawner = report.entities[2].1.expect("the spawner is spawned");
    world
        .model
        .set_local_transform(mover, Transform::from_translation([mover_x, 0.0, 0.0]))
        .unwrap();
    assert!(world.trigger_spawner_simple(spawner, &effective()));
    let made = run_for(&mut world, 1.0);
    assert_eq!(made.len(), 1);
    x_of(&world, made[0].1)
}

#[test]
fn a_marker_under_a_mover_places_the_spawnee_where_the_mover_has_taken_it() {
    // The marker stands 2 m from its mover: at rest the spawnee appears at x = 2; with the mover
    // carried 40 m on (the cable car of `2_4_woodstock`), at x = 42, not where the car began.
    let rest = spawnee_x_with_the_mover_at(0.0);
    assert!((rest - 2.0).abs() < 1e-4, "{rest}");
    assert!((spawnee_x_with_the_mover_at(40.0) - 42.0).abs() < 1e-4);
}

#[test]
fn spawnees_that_picked_a_marker_are_spread_by_the_markers_own_formation() {
    // T09-114: the one marker (2 m on x) has a line formation 6 m long: the three spawnees stand
    // at x = -1, 2 and 5 instead of all on the marker.
    let (records, formation) = marker_records();
    let marker = with_member(
        records[1].clone(),
        "CFormationMarkerEntity",
        "2",
        RecordValue::Ref(Some(901)),
    );
    let line = object(
        901,
        "CLineFormation",
        &[("CLineFormation", "1", RecordValue::Float(6.0))],
    );
    let mut world = GameplayWorld::new();
    world.set_spawner_objects([formation, (901, line)].into());
    let spawner = with_member(
        spawner(100, 200, &Spec::new(3, 1)),
        "SSpawnerEntity",
        "54",
        RecordValue::Ref(Some(900)),
    );
    let all = vec![records[0].clone(), marker, spawner, puppet(200)];
    let report = world.spawn_records(&all);
    let spawner = report.entities[2].1.expect("the spawner is spawned");
    assert!(world.trigger_spawner_simple(spawner, &effective()));
    let made = run_for(&mut world, 3.0);
    assert_eq!(made.len(), 3);
    let mut xs: Vec<f32> = made.iter().map(|m| x_of(&world, m.1)).collect();
    xs.sort_by(f32::total_cmp);
    for (got, want) in xs.iter().zip([-1.0, 2.0, 5.0]) {
        assert!((got - want).abs() < 1e-3, "{xs:?}");
    }
}

// ---- T09-085: the Sirius traffic ---------------------------------------------------------------

/// The original's `PauseSpawning` is an empty function (`spawner-state-machine.md` section 5): the
/// traffic macro of `7_2_City_Part_II` pauses its spawner at every chapter start and the cars keep
/// coming. The spawner here made the first spawnee and then stood still.
#[test]
fn pausing_a_spawner_changes_nothing() {
    let mut spec = Spec::new(4, 4);
    spec.single = 1.0;
    let (mut world, id) = world_with(&spec);
    assert!(world.trigger_spawner_simple(id, &effective()));
    let first = run_for(&mut world, 1.5);
    assert!(
        !first.is_empty() && first.len() < 4,
        "{} spawned",
        first.len()
    );
    assert_eq!(
        world.boss_action(&[id], "PauseSpawning", &[]),
        Some(crate::macros::ActionOutcome::Done),
        "it is a known command of a spawner"
    );
    let rest = run_for(&mut world, 10.0);
    assert_eq!(first.len() + rest.len(), 4, "the spawner went on");
    // And it is still only a command of a spawner.
    let other = world.spawn_records(&[puppet(300)]).entities[0].1.unwrap();
    assert_eq!(world.boss_action(&[other], "PauseSpawning", &[]), None);
}

/// A copy of a multi-spawner's aircraft template takes the template's default tactic and flies its
/// path (the four `Sirius_Car05_*` cars: `ep_henTacticEntity` of the template's own record, a
/// marker mover with no marker of its own, so the closest marker to the car).
#[test]
fn a_multi_spawner_copy_flies_the_tactic_of_its_template() {
    use crate::markers::PathMarker;
    use crate::tactics::TacticMoverKind;
    use crate::tactics::{InitialDirection, MoverSpec, OnLastMarker, OrderedParams, TacticDef};
    use ss2_physics::query::QueryWorld;

    let mut world = GameplayWorld::new();
    world.set_spawner_objects(
        [
            (
                950,
                object(
                    950,
                    "CSpawnTemplateProvider",
                    &[(
                        "CSpawnTemplateProvider",
                        "1",
                        RecordValue::List(vec![RecordValue::Ref(Some(951))]),
                    )],
                ),
            ),
            (
                951,
                object(
                    951,
                    "CWeightedSpawnTemplate",
                    &[
                        ("CWeightedSpawnTemplate", "4", RecordValue::Ref(Some(210))),
                        ("CWeightedSpawnTemplate", "3", RecordValue::Int(10)),
                    ],
                ),
            ),
        ]
        .into(),
    );
    let multi = Record::new(300, "SMultiSpawnerEntity")
        .member("SMultiSpawnerProperties", "2", RecordValue::Ref(Some(950)))
        .member("SMultiSpawnerProperties", "3", RecordValue::Int(0))
        .member("SMultiSpawnerProperties", "4", RecordValue::Float(0.5));
    let car = puppet(210)
        .member("SPuppetEntity", "40", RecordValue::Int(1))
        .member(
            "SPuppetProperties",
            "ep_henTacticEntity",
            RecordValue::Ref(Some(400)),
        );
    let tactic = Record::new(400, "STacticEntity");
    let spec = Spec::new(1, 1);
    let report = world.spawn_records(&[spawner(100, 300, &spec), multi, car, tactic]);
    let spawner_id = report.entities[0].1.unwrap();
    let tactic_id = report
        .entities
        .iter()
        .find(|(record, _)| *record == 400)
        .and_then(|(_, id)| *id)
        .expect("the tactic entity exists");
    // A path of three markers 20 m apart along -z, the closest one 20 m from the car.
    for k in 1..=3u32 {
        world.insert_marker(
            EntityId::new(1000 + k, 0),
            PathMarker {
                position: Vec3::new(1.0, 2.0, 3.0 - 20.0 * k as f32),
                rotation: ss2_core::math::Quat::IDENTITY,
                next: (k < 3).then(|| EntityId::new(1001 + k, 0)),
                back: (k > 1).then(|| EntityId::new(999 + k, 0)),
                number: 7000 + k,
            },
        );
    }
    world.insert_tactic(
        tactic_id,
        TacticDef {
            mover: Some(MoverSpec {
                kind: TacticMoverKind::Ordered(OrderedParams {
                    initial: InitialDirection::Forward,
                    change_period: -1.0,
                    wait_min: 0.0,
                    wait_max: 0.0,
                    on_last: OnLastMarker::GoBack,
                }),
                speed_multiplier: 4.0,
                look_at_foe: false,
            }),
            auto_off_time: -1.0,
            auto_off_distance: -1.0,
            stop_when_has_foe: false,
            next: None,
            marker: None,
        },
    );
    assert!(world.trigger_spawner_simple(spawner_id, &effective()));
    let made = run_for(&mut world, 1.0);
    assert_eq!(made.len(), 1, "one car");
    let copy = made[0].1;
    {
        let p = world.puppet(copy).unwrap();
        assert_eq!(
            p.patrol.default_tactic,
            Some(tactic_id),
            "the copy's tactic"
        );
        assert_eq!(p.patrol.desired_tactic, Some(tactic_id));
    }
    let start = world.puppet(copy).unwrap().position;
    let physics = QueryWorld::new();
    let profile = crate::entities::AiProfile::default();
    for _ in 0..600 {
        world.think_ai(&physics, &[], &profile, 1.0 / 60.0);
    }
    let p = world.puppet(copy).unwrap();
    assert!(
        p.position.z < start.z - 15.0,
        "the car flew its path: {:?} from {:?}",
        p.position,
        start
    );
    assert!(
        p.patrol.markers.last_reached.is_some(),
        "it reached a marker"
    );
}

/// T06-030: what a spawner makes is heard as it appears, unless the level keeps it quiet.
#[test]
fn a_spawnee_is_heard_as_it_appears_unless_its_spawner_is_quiet() {
    use crate::world_sounds::{SPAWN_SOUND, WorldSound};
    for (quiet, heard) in [(0, 2), (1, 0)] {
        let mut world = GameplayWorld::new();
        let spawner = with_member(
            spawner(100, 200, &Spec::new(2, 2)),
            "SSpawnerEntity",
            "en_bDisableSpawnSound",
            RecordValue::Int(quiet),
        );
        let report = world.spawn_records(&[spawner, puppet(200)]);
        let id = report.entities[0].1.unwrap();
        assert!(world.trigger_spawner_simple(id, &effective()));
        assert_eq!(run_for(&mut world, 2.0).len(), 2);
        let sounds = world.take_world_sounds();
        let of_it = |s: &&WorldSound| {
            matches!(s, WorldSound::Spawned { sound, position }
                if sound == SPAWN_SOUND && position.x == 5.0)
        };
        assert_eq!(sounds.iter().filter(of_it).count(), heard);
        assert_eq!(
            world.spawn_effect_sound_files().contains(SPAWN_SOUND),
            heard > 0
        );
    }
}

/// A spawner of `limit_type` makes one puppet that had a foe at time 0 and has had none since;
/// `change` then has its way with it, and the world looks at `now`.
fn lost(
    limit_type: i64,
    now: f32,
    change: impl FnOnce(&mut crate::entities::PuppetRuntime),
) -> bool {
    let (mut world, id) = world_with(&Spec {
        limit_type,
        ..Spec::new(1, 1)
    });
    assert!(world.trigger_spawner_simple(id, &effective()));
    let made = run_for(&mut world, 1.0)[0].1;
    let puppet = world.puppet_mut(made).unwrap();
    puppet.blackboard.foe = Some(crate::foe::Foe::Player(0));
    assert_eq!(world.remove_lost_enemies(), 0, "it has a foe");
    let puppet = world.puppet_mut(made).unwrap();
    puppet.blackboard.foe = None;
    change(puppet);
    world.ai_time = now;
    let killed = world.remove_lost_enemies();
    world.sync_deaths();
    let finished = world.named_event_counts().get("AllKilled") == Some(&1);
    assert_eq!(killed == 1, finished, "the spawner counts the dead");
    killed == 1
}

/// T09-794: an evil spawner's enemy that has lost its foe is removed after a minute, and every
/// other one stays.
#[test]
fn an_evil_spawnee_long_without_a_foe_is_removed() {
    assert!(lost(3, 60.5, |_| {}));
    assert!(!lost(3, 59.5, |_| {}), "not yet");
    assert!(
        !lost(3, 200.0, |p| p.purge.spawned_at = Some(196.0)),
        "just made"
    );
    assert!(!lost(2, 200.0, |_| {}), "a good spawner's");
    assert!(!lost(4, 200.0, |_| {}), "a misc spawner's");
    assert!(!lost(3, 200.0, |p| p.purge.spawned_at = None), "placed");
    assert!(
        !lost(3, 200.0, |p| p.blackboard.foe =
            Some(crate::foe::Foe::Player(0))),
        "a foe"
    );
    assert!(
        !lost(3, 200.0, |p| p.blackboard.last_seen_at = 150.0),
        "a foe seen lately"
    );
    assert!(!lost(3, 200.0, |p| p.script.boss = true), "a boss");
    assert!(!lost(3, 200.0, |p| p.invulnerable = true), "invulnerable");
    assert!(
        !lost(3, 200.0, |p| p.alignment = crate::entities::Alignment::Good),
        "a friend"
    );
    assert!(!lost(3, 200.0, |p| p.hidden = true), "hidden");
    assert!(!lost(3, 200.0, |p| p.health = 8_000.0), "a thing");
    assert!(
        !lost(3, 200.0, |p| p.params_path =
            Some("Puppets/Animals/Worm.ep".into())),
        "the worm"
    );
}

/// T09-794: a spawned puppet that never had a foe is not lost.
#[test]
fn a_spawnee_that_never_had_a_foe_stays() {
    let (mut world, id) = world_with(&Spec::new(1, 1));
    assert!(world.trigger_spawner_simple(id, &effective()));
    run_for(&mut world, 1.0);
    world.ai_time = 500.0;
    assert_eq!(world.remove_lost_enemies(), 0);
}

/// T09-794: a puppet that sees through walls counts its foe as seen while it holds one.
#[test]
fn a_foe_held_by_one_that_sees_through_walls_counts_as_seen() {
    assert!(!lost(3, 200.0, |p| {
        p.senses.sensitivity = crate::senses::Sensitivity::SeeThroughWalls;
        p.blackboard.foe = Some(crate::foe::Foe::Player(0));
    }));
    let (mut world, id) = world_with(&Spec::new(1, 1));
    assert!(world.trigger_spawner_simple(id, &effective()));
    let made = run_for(&mut world, 1.0)[0].1;
    let puppet = world.puppet_mut(made).unwrap();
    puppet.senses.sensitivity = crate::senses::Sensitivity::SeeThroughWalls;
    puppet.blackboard.foe = Some(crate::foe::Foe::Player(0));
    world.remove_lost_enemies();
    world.ai_time = 200.0;
    world.remove_lost_enemies();
    world.puppet_mut(made).unwrap().blackboard.foe = None;
    world.ai_time = 230.0;
    assert_eq!(world.remove_lost_enemies(), 0, "seen 30 s ago");
    world.ai_time = 261.0;
    assert_eq!(world.remove_lost_enemies(), 1);
}

/// T09-794: below or above the level's enemy heights a spawned puppet dies, foe or not.
#[test]
fn a_spawnee_out_of_the_enemy_heights_dies() {
    let at = |limit_type: i64, y: f32, change: fn(&mut crate::entities::PuppetRuntime)| {
        let (mut world, id) = world_with(&Spec {
            limit_type,
            ..Spec::new(1, 1)
        });
        assert!(world.trigger_spawner_simple(id, &effective()));
        let made = run_for(&mut world, 1.0)[0].1;
        world.ai_time = 6.0;
        let puppet = world.puppet_mut(made).unwrap();
        puppet.position.y = y;
        change(puppet);
        world.set_enemy_heights(Some(-50), None);
        world.remove_lost_enemies() == 1
    };
    assert!(at(3, -51.0, |_| {}));
    assert!(at(3, 181.0, |_| {}));
    assert!(!at(3, -49.0, |_| {}));
    assert!(!at(3, 179.0, |_| {}));
    assert!(at(3, -51.0, |p| p.invulnerable = true));
    assert!(at(3, -51.0, |p| p.alignment = crate::entities::Alignment::Good));
    assert!(!at(3, -51.0, |p| p.script.boss = true), "a boss");
    assert!(!at(4, -51.0, |_| {}), "a misc spawner's");
    assert!(!at(3, -51.0, |p| p.purge.spawned_at = None), "placed");
    // Our own: one that appears above the height has time to come down (a fighter of `1_4`).
    assert!(!at(3, 185.0, |p| p.purge.spawned_at = Some(2.0)), "new");
}

/// T09-794: a co-op replica removes nobody.
#[test]
fn a_replica_removes_no_enemy() {
    let (mut world, id) = world_with(&Spec::new(1, 1));
    assert!(world.trigger_spawner_simple(id, &effective()));
    let made = run_for(&mut world, 1.0)[0].1;
    world.puppet_mut(made).unwrap().position.y = -1000.0;
    world.replica_mode = true;
    assert_eq!(world.remove_lost_enemies(), 0);
}

/// T09-794: the enemy heights are the level's, not the save's.
#[test]
fn the_enemy_heights_are_taken_from_the_fresh_level() {
    let mut fresh = GameplayWorld::new();
    fresh.set_enemy_heights(Some(-200), Some(300));
    let mut loaded = GameplayWorld::new();
    loaded.adopt_level_data(&fresh);
    assert_eq!(loaded.enemy_heights, fresh.enemy_heights);
}

/// T09-804: the stop chance decides whether the source stands while it lets a spawnee go.
#[test]
fn a_spawn_source_stands_only_when_its_stop_chance_says_so() {
    for (chance, stands) in [(0.0, false), (1.0, true)] {
        let (mut world, _, source) =
            stopping_source(1, 1, source_clips(2.0, &[1.0]), chance, false);
        run_for(&mut world, 0.5);
        let run = &world.spawn_source_runs[&source];
        assert_eq!(run.stands(), stands, "chance {chance}");
        assert!(run.is_releasing());
        assert_eq!(run.facing(), None);
    }
}

/// T09-804: a source that matches the throw direction turns to it before its clip starts.
#[test]
fn a_spawn_source_turns_to_where_it_throws() {
    let (mut world, _, source) = stopping_source(1, 1, source_clips(2.0, &[1.0]), 1.0, true);
    let puppet = world.puppet_mut(source).unwrap();
    puppet.motion = Some(crate::motion::tests::walker());
    puppet.model_transform = ss2_core::math::Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2);
    while !world.spawn_source_runs.contains_key(&source) {
        run_for(&mut world, TICK);
    }
    run_for(&mut world, TICK);
    let run = &world.spawn_source_runs[&source];
    let (heading, rate) = run.facing().expect("it turns");
    assert!(
        heading.abs() < 1e-3,
        "the spawner throws down -z: {heading}"
    );
    assert!(rate > 0.0);
    assert!(!playing(&world, source), "the clip waits for the turn");
    run_for(
        &mut world,
        f64::from(std::f32::consts::FRAC_PI_2 / rate) + 0.1,
    );
    assert!(playing(&world, source));
}

#[test]
fn a_markers_launcher_has_the_power_its_data_gives() {
    let object = Record::new(1, "SMarkersLauncher")
        .member("SMarkersLauncher", "1", RecordValue::Struct(Vec::new()))
        .member("SMarkersLauncher", "2", RecordValue::Float(0.5));
    let launcher = launcher_of(&object, &[], &BTreeMap::new(), &|_| None);
    assert!(matches!(launcher, Some(Launcher::Markers { power, .. }) if power == 0.5));
}

/// T09-825: a spawnee whose spawn configuration names an animation plays it first, and its brain
/// takes no foe until the clip is over less the model's blend time.
#[test]
fn a_spawnee_rises_with_its_animation_before_its_brain_starts() {
    let mut world = GameplayWorld::new();
    let effect = object(
        920,
        "CSpawnEffectConfiguration",
        &[(
            "CSpawnEffectConfiguration",
            "sfxc_idSpawneeAnimation",
            RecordValue::Text("Getup".into()),
        )],
    );
    world.set_spawner_objects([(920, effect)].into());
    let report = world.spawn_records(&[
        with_member(
            spawner(100, 200, &Spec::new(1, 1)),
            "SSpawnerEntity",
            "en_sfcSpawnEffectConfig",
            RecordValue::Ref(Some(920)),
        ),
        with_member(
            puppet(200),
            "SPuppetEntity",
            "en_pppPuppetParams",
            RecordValue::File("content/test/puppet.ep".into()),
        ),
    ]);
    let id = report.entities[0].1.unwrap();
    world.set_puppet_model_clips(
        "content/test/puppet.ep",
        std::sync::Arc::new(ModelClips::with_full_clips([Clip::plain("Getup", 1.2)])),
        0.2,
    );
    let made = world.trigger_spawner_spawn_one(id).expect("made at once");
    assert_eq!(world.macro_animations(made).len(), 1, "the clip is playing");
    world.puppet_mut(made).unwrap().passive = false;
    let physics = QueryWorld::new();
    let player = [Vec3::new(1.0, 3.7, -5.0)];
    let profile = AiProfile::default();
    for _ in 0..45 {
        let _ = world.think_ai(&physics, &player, &profile, 1.0 / 60.0);
    }
    assert_eq!(world.puppet(made).unwrap().blackboard.foe, None, "rising");
    for _ in 0..90 {
        let _ = world.think_ai(&physics, &player, &profile, 1.0 / 60.0);
    }
    assert!(world.puppet(made).unwrap().blackboard.foe.is_some());
}

/// T09-825: `SpawnOne` is counted and announced like any spawn, makes no more than the total, and
/// leaves the spawner to no other command.
#[test]
fn spawn_one_is_counted_and_stops_at_the_total() {
    let (mut world, id) = world_with(&Spec::new(2, 2));
    assert!(world.trigger_spawner_spawn_one(id).is_some());
    assert!(world.trigger_spawner_spawn_one(id).is_some());
    assert_eq!(world.trigger_spawner_spawn_one(id), None, "all made");
    let counts = world.named_event_counts();
    assert_eq!(counts.get("OneSpawned"), Some(&2));
    assert_eq!(counts.get("GroupSpawned"), Some(&2), "its group is 1");
    assert_eq!(counts.get("AllSpawned"), Some(&1));
    assert!(!world.trigger_spawner_simple(id, &effective()));
}

/// T09-825: the spawn effect of the configuration plays before a `SpawnOne` spawnee.
#[test]
fn spawn_one_waits_for_its_spawn_effect() {
    let mut world = GameplayWorld::new();
    let effect = object(
        920,
        "CSpawnEffectConfiguration",
        &[
            (
                "CSpawnEffectConfiguration",
                "sfx_fSpawnDelay",
                RecordValue::Float(0.9),
            ),
            (
                "CSpawnEffectConfiguration",
                "sfxc_pbsSound",
                RecordValue::File("Appear.wav".into()),
            ),
        ],
    );
    world.set_spawner_objects([(920, effect)].into());
    let report = world.spawn_records(&[
        with_member(
            spawner(100, 200, &Spec::new(1, 1)),
            "SSpawnerEntity",
            "en_sfcSpawnEffectConfig",
            RecordValue::Ref(Some(920)),
        ),
        puppet(200),
    ]);
    let id = report.entities[0].1.unwrap();
    let before = world.puppet_count();
    assert_eq!(world.trigger_spawner_spawn_one(id), None);
    assert_eq!(world.puppet_count(), before, "the effect is playing");
    assert_eq!(world.take_world_sounds().len(), 1);
    assert_eq!(run_for(&mut world, 1.0).len(), 1);
}

/// T09-825: the `All...` events come when the count reaches the total, not again for every one
/// past it (a death spawner that many enemies share goes on past its total).
#[test]
fn all_killed_is_raised_once_by_a_spawner_that_goes_past_its_total() {
    let (mut world, id) = world_with(&Spec::new(1, 1));
    let at = Placement::at(Vec3::ZERO);
    for _ in 0..2 {
        let made = world.death_spawn(id, at).expect("a spawnee");
        world.credit_spawnee_death(made);
    }
    let counts = world.named_event_counts();
    assert_eq!(counts.get("OneKilled"), Some(&2));
    assert_eq!(counts.get("AllKilled"), Some(&1));
}

/// T09-825: a spawner that a co-op session doubles raises its `One...` events every second
/// spawnee, its `Group...` events at the level's own group and its `All...` events at the doubled
/// total.
#[test]
fn a_multiplied_spawner_thins_its_one_events() {
    use crate::difficulty::Milli;
    let doubled = Effective::new(
        DifficultyTable::PC.get(Difficulty::Normal),
        &CoopScaling::new(Milli::ZERO, Milli::from_thousandths(1000)).unwrap(),
        2,
    )
    .unwrap();
    let (mut world, id) = world_with(&Spec::new(2, 2));
    world.set_enemy_multiplier(2);
    assert!(world.trigger_spawner_simple(id, &doubled));
    let made = run_for(&mut world, 3.0);
    assert_eq!(made.len(), 4);
    for (_, spawnee) in made {
        world.credit_spawnee_death(spawnee);
    }
    let counts = world.named_event_counts();
    assert_eq!(counts.get("OneSpawned"), Some(&2));
    assert_eq!(counts.get("GroupSpawned"), Some(&2));
    assert_eq!(counts.get("AllSpawned"), Some(&1));
    assert_eq!(counts.get("OneKilled"), Some(&2));
    assert_eq!(counts.get("GroupKilled"), Some(&2));
    assert_eq!(counts.get("AllKilled"), Some(&1));
}

/// T09-825: the spawn effect of the configuration plays before a death spawner's spawnee.
#[test]
fn a_death_spawner_waits_for_its_spawn_effect() {
    let mut world = GameplayWorld::new();
    let effect = object(
        920,
        "CSpawnEffectConfiguration",
        &[
            (
                "CSpawnEffectConfiguration",
                "sfx_fSpawnDelay",
                RecordValue::Float(0.9),
            ),
            (
                "CSpawnEffectConfiguration",
                "sfxc_pbsSound",
                RecordValue::File("Appear.wav".into()),
            ),
        ],
    );
    world.set_spawner_objects([(920, effect)].into());
    let report = world.spawn_records(&[
        with_member(
            spawner(100, 200, &Spec::new(1, 1)),
            "SSpawnerEntity",
            "en_sfcSpawnEffectConfig",
            RecordValue::Ref(Some(920)),
        ),
        puppet(200),
    ]);
    let id = report.entities[0].1.unwrap();
    let before = world.puppet_count();
    assert_eq!(world.death_spawn(id, Placement::at(Vec3::ZERO)), None);
    assert_eq!(world.puppet_count(), before, "the effect is playing");
    assert_eq!(run_for(&mut world, 1.0).len(), 1);
}

/// T09-827: the source dies while the spawner waits for its next `SpawnGroup`: the rest counts as killed.
#[test]
fn a_group_spawner_between_commands_hears_of_its_source_s_death() {
    let mut world = GameplayWorld::new();
    world.set_spawner_objects([(300, object(300, "CSpawnEffectConfiguration", &[]))].into());
    let two_groups = with_member(
        spawner(100, 200, &Spec::new(4, 2)),
        "SSpawnerEntity",
        "en_sfcSpawnEffectConfig",
        RecordValue::Ref(Some(300)),
    );
    let report = world.spawn_records(&[two_groups, puppet(200), puppet(201)]);
    let (id, source) = (report.entities[0].1.unwrap(), report.entities[2].1.unwrap());
    world.set_spawn_source(id, Some(source));
    assert!(world.trigger_spawner_group(id, &effective()));
    let made = run_for(&mut world, 60.0);
    assert_eq!(
        made.len(),
        2,
        "one group, the other waits for the next command"
    );
    world.puppets.get_mut(&source).unwrap().alive = false;
    run_for(&mut world, 0.1);
    for (_, spawnee) in made {
        world.credit_spawnee_death(spawnee);
    }
    assert_eq!(world.named_event_counts().get("AllKilled"), Some(&1));
}

#[test]
fn spawn_one_on_a_running_spawner_ends_its_procedure() {
    // T09-827: counted into the run; the pending spawn still comes, one more follows it, and
    // nothing after that.
    let (mut world, id) = world_with(&Spec {
        single: 1.0,
        ..Spec::new(10, 5)
    });
    assert!(world.trigger_spawner_simple(id, &effective()));
    assert_eq!(run_for(&mut world, 0.5).len(), 1);
    assert!(world.trigger_spawner_spawn_one(id).is_some());
    let rt = &world.spawners[0];
    assert_eq!((rt.group, rt.event_group), (5, 1), "the formation keeps 5");
    assert_eq!(run_for(&mut world, 10.0).len(), 2);
    let counts = world.named_event_counts();
    assert_eq!(counts.get("OneSpawned"), Some(&4));
    assert_eq!(counts.get("AllSpawned"), None);
}

/// T09-817: the group a multiplied spawner fits to its formation reaches the running spawner, one
/// made after the other too, and a tweak of its delays keeps only the first and the shortest.
#[test]
fn a_multiplied_spawner_hands_its_formation_the_fitted_group() {
    let run = |delays: Option<[f32; 3]>| {
        let mut world = GameplayWorld::new();
        world.set_spawner_objects([line_formation()].into());
        let spawner = with_member(
            spawner(100, 200, &Spec::new(3, 2)),
            "SSpawnerEntity",
            "54",
            RecordValue::Ref(Some(900)),
        );
        let report = world.spawn_records(&[spawner, puppet(200)]);
        let id = report.entities[0].1.unwrap();
        world.spawner_setups.get_mut(&id).unwrap().tweaks.delays = delays;
        world.set_enemy_multiplier(2);
        assert!(world.trigger_spawner_simple(id, &effective()));
        let rt = &world.spawners[0];
        (rt.group, rt.delay_group, rt.delay_initial)
    };
    // A 10 m line for a small enemy (3 m apart): 4 places.
    let (group, _, _) = run(None);
    assert_eq!(group, 4);
    let (group, between_groups, first) = run(Some([7.0, 9.0, 11.0]));
    assert_eq!(group, 4);
    assert_eq!(first, 11.0, "the tweak's first delay");
    assert!(between_groups < 9.0, "the curve's, not the tweak's");
}

/// T09-949: and every group stands in the whole formation, not in a part of a longer one.
#[test]
fn each_group_of_a_multiplied_spawner_fills_the_formation() {
    let mut world = GameplayWorld::new();
    world.set_spawner_objects([line_formation()].into());
    let spawner = with_member(
        spawner(100, 200, &Spec::new(4, 2)),
        "SSpawnerEntity",
        "54",
        RecordValue::Ref(Some(900)),
    );
    let report = world.spawn_records(&[spawner, puppet(200)]);
    let id = report.entities[0].1.unwrap();
    world.set_enemy_multiplier(2);
    assert!(world.trigger_spawner_simple(id, &effective()));
    let (total, group) = (world.spawners[0].total, world.spawners[0].group);
    assert_eq!((total, group), (8, 4));
    let made = run_for(&mut world, 60.0);
    let xs: Vec<f32> = made.iter().map(|(_, e)| x_of(&world, *e)).collect();
    assert_eq!(xs.len(), 8);
    assert_eq!((xs[0], xs[3]), (0.0, 10.0), "{xs:?}");
    assert_eq!(xs[..4], xs[4..]);
}

/// T09-817: a markers launcher's first marker names the formation the group is fitted to.
#[test]
fn a_markers_launchers_first_marker_names_the_formation_of_the_group() {
    let mut world = GameplayWorld::new();
    let entry = object(0, "", &[("", "0", RecordValue::Ref(Some(300)))]);
    let list = RecordValue::Struct(vec![RecordMember::new(
        "",
        "0",
        RecordValue::List(vec![RecordValue::Struct(entry.members)]),
    )]);
    let launcher = object(901, "SMarkersLauncher", &[("SMarkersLauncher", "1", list)]);
    world.set_spawner_objects([line_formation(), (901, launcher)].into());
    let marker = Record {
        placement: Some(Transform::from_translation([0.0, 0.0, 0.0])),
        ..Record::new(300, "CFormationMarkerEntity")
    }
    .member("CFormationMarkerEntity", "2", RecordValue::Ref(Some(900)));
    let spawner = with_member(
        spawner(100, 200, &Spec::new(3, 1)),
        "SSpawnerEntity",
        "32",
        RecordValue::Ref(Some(901)),
    );
    let report = world.spawn_records(&[spawner, puppet(200), marker]);
    let id = report.entities[0].1.unwrap();
    world.set_enemy_multiplier(2);
    assert!(world.trigger_spawner_simple(id, &effective()));
    assert_eq!(world.spawners[0].group, 4);
}
