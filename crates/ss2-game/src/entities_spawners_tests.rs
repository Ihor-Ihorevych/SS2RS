//! Tests of the spawner state machine (`entities_spawners`, T09-083): the cost of the hops, the
//! counting events, the slot check and the credit of deaths and pickups.

use ss2_sim::{EntityId, Record, RecordValue, Transform};

use super::*;
use crate::difficulty::{CoopScaling, Difficulty, DifficultyTable, Effective};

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
    // Enemy multiplier 2 turns the lag-factor gate on: lag factor 1 per spawner, limit 1.5.
    let (mut world, id) = world_with(&Spec::new(2, 1));
    world.set_enemy_multiplier(2);
    world.set_chapter_spawn_limit(Some(1.5));
    assert!(world.trigger_spawner_simple(id, &effective()));
    let made = run_for(&mut world, 3.0);
    assert_eq!(
        made.len(),
        1,
        "the second is refused: 1 + 1 is not below 1.5"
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
    let later = run_for(&mut world, 1.5);
    assert_eq!(later.len(), 1, "allowed at the next attempt");
    assert!(later[0].0 - at <= f64::from(SLOT_RETRY_SECONDS) + hops(3.0) + 2.0 * TICK);
}

#[test]
fn with_the_single_player_multiplier_nothing_is_refused_and_the_lag_factor_round_trips() {
    let (mut world, id) = world_with(&Spec::new(3, 3));
    world.set_chapter_spawn_limit(Some(1.0));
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
