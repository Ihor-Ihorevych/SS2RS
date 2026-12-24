use ss2_core::math::Vec3;
use ss2_physics::query::QueryWorld;
use ss2_sim::{EntityId, Record, RecordValue, Transform};

use super::AttackTarget;
use crate::ai::AiProfile;
use crate::entities::{GameplayWorld, player_entity_id};
use crate::foe::{Foe, Rank};
use crate::macros::MacroValue;
use crate::player_hull::PlayerHull;
use crate::projectile::{DamageHit, DamageTarget as _, DamageType};

const EVIL: i64 = 1;
const GOOD: i64 = 0;
const VILLAGER: i64 = 3;

fn puppet(id: u32, at: Vec3, alignment: i64) -> Record {
    Record {
        placement: Some(Transform::from_translation(at.to_array())),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
    .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
    .member(
        "SPuppetEntity",
        "en_baAlignment",
        RecordValue::Int(alignment),
    )
}

fn world_of(records: &[Record]) -> (GameplayWorld, Vec<EntityId>) {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(records);
    let ids: Vec<EntityId> = report.entities.iter().map(|&(_, id)| id.unwrap()).collect();
    for (record, &id) in records.iter().zip(&ids) {
        let at = record.placement.unwrap().translation;
        world.puppet_mut(id).unwrap().position = Vec3::from_array(at);
    }
    (world, ids)
}

fn run(world: &mut GameplayWorld, player: Vec3, ticks: usize) {
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    for _ in 0..ticks {
        let _ = world.think_ai(&physics, &[player], &profile, 1.0 / 60.0);
    }
}

fn foe(world: &GameplayWorld, id: EntityId) -> Option<Foe> {
    world.puppet(id).unwrap().blackboard.foe
}

fn command(world: &mut GameplayWorld, id: EntityId, name: &str, args: &[MacroValue]) {
    assert!(world.foe_action(&[id], name, args).is_some(), "{name}");
}

fn kill(world: &mut GameplayWorld, id: EntityId) {
    world.puppet_mut(id).unwrap().alive = false;
}

/// Ticks for a puppet to look, wait out its reaction delay (0.5 s) and take its first foe.
const REACTION: usize = 40;

/// Past everybody's sight, so only the other puppets are around.
const NOWHERE: Vec3 = Vec3::new(0.0, 1.0, 5000.0);

#[test]
fn friends_and_enemies_fight_and_villagers_are_left_alone() {
    let (mut world, ids) = world_of(&[
        puppet(1, Vec3::ZERO, EVIL),
        puppet(2, Vec3::new(20.0, 0.0, 0.0), GOOD),
        puppet(3, Vec3::new(-20.0, 0.0, 0.0), VILLAGER),
    ]);
    run(&mut world, NOWHERE, REACTION);
    let (evil, good, villager) = (ids[0], ids[1], ids[2]);
    assert_eq!(foe(&world, good), Some(Foe::Puppet(evil)));
    assert_eq!(foe(&world, villager), Some(Foe::Puppet(evil)));
    assert_ne!(foe(&world, evil), Some(Foe::Puppet(villager)));
    assert!(matches!(
        world.attack_target(good),
        AttackTarget::Puppet { .. }
    ));
}

#[test]
fn disabled_player_foes_leave_the_others_until_enabled_again() {
    let (mut world, ids) = world_of(&[
        puppet(1, Vec3::ZERO, EVIL),
        puppet(2, Vec3::new(20.0, 0.0, 0.0), GOOD),
    ]);
    let (evil, good) = (ids[0], ids[1]);
    let close = Vec3::new(1.0, 1.0, 1.0);
    command(&mut world, evil, "macDisablePlayerFoes", &[]);
    // The player stands next to it and is ignored.
    run(&mut world, close, REACTION);
    assert_eq!(foe(&world, evil), Some(Foe::Puppet(good)));

    // The friend dies and players are still refused.
    kill(&mut world, good);
    run(&mut world, close, 5);
    assert_eq!(foe(&world, evil), None);

    let enable = [MacroValue::Bool(false)];
    command(&mut world, evil, "macDisablePlayerFoes", &enable);
    run(&mut world, close, 5);
    assert_eq!(foe(&world, evil), Some(Foe::Player(0)));
}

#[test]
fn an_evil_puppet_goes_to_the_player_when_its_other_foe_dies() {
    let (mut world, ids) = world_of(&[
        puppet(1, Vec3::ZERO, EVIL),
        puppet(2, Vec3::new(20.0, 0.0, 0.0), GOOD),
    ]);
    let (evil, good) = (ids[0], ids[1]);
    let enable = [MacroValue::Bool(false)];
    command(&mut world, evil, "macDisablePlayerFoes", &[]);
    run(&mut world, NOWHERE, REACTION);
    assert_eq!(foe(&world, evil), Some(Foe::Puppet(good)));
    command(&mut world, evil, "macDisablePlayerFoes", &enable);
    kill(&mut world, good);
    run(&mut world, NOWHERE, 3);
    // Far past its sight: an evil puppet whose last foe was no player takes the closest one.
    assert_eq!(foe(&world, evil), Some(Foe::Player(0)));
}

#[test]
fn damage_turns_a_puppet_on_whoever_did_it() {
    let (mut world, ids) = world_of(&[
        puppet(1, Vec3::ZERO, EVIL),
        puppet(2, Vec3::new(20.0, 0.0, 0.0), GOOD),
        puppet(3, Vec3::new(-20.0, 0.0, 0.0), EVIL),
    ]);
    let (evil, good, other) = (ids[0], ids[1], ids[2]);
    run(&mut world, NOWHERE, REACTION);
    assert_eq!(foe(&world, evil), Some(Foe::Puppet(good)));
    let player = Vec3::new(0.0, 1.0, 200.0);
    let hit_by = |world: &mut GameplayWorld, dealer| {
        let victim = world.puppet_mut(evil).unwrap();
        victim.receive_damage(DamageHit {
            impulse: None,
            amount: 5.0,
            damage_type: DamageType::Unset,
            dealer,
            direction: Vec3::ZERO,
            point: Vec3::ZERO,
        });
    };
    // Its own side does not make a foe.
    let dealer = world.puppet(other).unwrap().target_id();
    hit_by(&mut world, dealer);
    run(&mut world, player, 2);
    assert_eq!(foe(&world, evil), Some(Foe::Puppet(good)));
    // The player does.
    hit_by(&mut world, crate::play::PLAYER_TARGET);
    run(&mut world, player, 2);
    assert_eq!(foe(&world, evil), Some(Foe::Player(0)));
}

/// T09-750 (`OnTouchedByBrain`): whoever runs into a puppet becomes its foe over one that damaged
/// it, when their sides may fight; a hunted foe is kept.
#[test]
fn a_touch_turns_a_puppet_on_whoever_ran_into_it() {
    let (mut world, ids) = world_of(&[
        puppet(1, Vec3::ZERO, EVIL),
        puppet(2, Vec3::new(20.0, 0.0, 0.0), GOOD),
        puppet(3, Vec3::new(-20.0, 0.0, 0.0), EVIL),
        puppet(4, Vec3::new(0.0, 0.0, 20.0), GOOD),
    ]);
    let (evil, held, own_side, toucher) = (ids[0], ids[1], ids[2], ids[3]);
    let assign = |world: &mut GameplayWorld, rank| {
        let puppet = world.puppet_mut(evil).unwrap();
        puppet.foes.take(Foe::Puppet(held), rank);
        puppet.blackboard.foe = Some(Foe::Puppet(held));
    };
    let touch = |world: &mut GameplayWorld, by| {
        let by = world.puppet(by).unwrap().target_id();
        world.puppet_mut(evil).unwrap().touched_by = Some(by);
        run(world, NOWHERE, 2);
    };
    assign(&mut world, Rank::Damaged);
    touch(&mut world, own_side);
    assert_eq!(foe(&world, evil), Some(Foe::Puppet(held)), "its own side");
    touch(&mut world, toucher);
    assert_eq!(foe(&world, evil), Some(Foe::Puppet(toucher)));
    assign(&mut world, Rank::Hunting);
    touch(&mut world, toucher);
    assert_eq!(foe(&world, evil), Some(Foe::Puppet(held)), "hunted");
}

#[test]
fn a_hunted_foe_is_taken_whatever_the_distance() {
    let (mut world, ids) = world_of(&[
        puppet(1, Vec3::ZERO, EVIL),
        puppet(2, Vec3::new(4000.0, 0.0, 0.0), GOOD),
    ]);
    let (evil, good) = (ids[0], ids[1]);
    command(&mut world, evil, "HuntFoe", &[MacroValue::Entity(good)]);
    assert_eq!(foe(&world, evil), Some(Foe::Puppet(good)));
    // A hunted foe is not replaced by another of the same rank.
    let player = [MacroValue::Entity(player_entity_id(0))];
    command(&mut world, evil, "HuntFoe", &player);
    assert_eq!(foe(&world, evil), Some(Foe::Puppet(good)));
}

#[test]
fn a_forced_foe_need_not_be_an_enemy() {
    let (mut world, ids) = world_of(&[
        puppet(1, Vec3::ZERO, EVIL),
        puppet(2, Vec3::new(0.0, 0.0, -4000.0), VILLAGER),
    ]);
    let (evil, villager) = (ids[0], ids[1]);
    run(&mut world, NOWHERE, 2);
    command(&mut world, evil, "HuntFoe", &[MacroValue::Entity(villager)]);
    assert_eq!(foe(&world, evil), None);
    command(
        &mut world,
        evil,
        "ForceFoe",
        &[MacroValue::Entity(villager)],
    );
    run(&mut world, NOWHERE, 2);
    assert_eq!(foe(&world, evil), Some(Foe::Puppet(villager)));
}

/// The seconds an evil puppet beside the player (seen from the first look) takes to have him
/// as its foe on `level`.
fn reaction_seconds(level: crate::difficulty::Difficulty) -> f32 {
    use crate::difficulty::{CoopScaling, DifficultyTable, Effective};
    let (mut world, ids) = world_of(&[puppet(1, Vec3::ZERO, EVIL)]);
    world.set_spawn_effective(
        Effective::new(DifficultyTable::PC.get(level), &CoopScaling::NONE, 1).expect("one player"),
    );
    let (physics, profile) = (QueryWorld::new(), AiProfile::default());
    let mut waited = 0.0;
    while foe(&world, ids[0]).is_none() {
        assert!(waited < 3.0, "no foe on {level:?}");
        let _ = world.think_ai(&physics, &[Vec3::new(5.0, 1.0, 0.0)], &profile, 1.0 / 60.0);
        waited += 1.0 / 60.0;
    }
    waited
}

#[test]
fn a_seen_player_becomes_the_foe_after_the_reaction_delay_of_the_difficulty() {
    use crate::difficulty::Difficulty;
    // 0.5 s times 1.5 (Tourist), 1 (Normal) and 0.25 (Serious), after the first look (one
    // tick after the birth), to a tick.
    let (tourist, normal, serious) = (
        reaction_seconds(Difficulty::Tourist),
        reaction_seconds(Difficulty::Normal),
        reaction_seconds(Difficulty::Serious),
    );
    assert!((0.75..0.82).contains(&tourist), "{tourist}");
    assert!((0.5..0.57).contains(&normal), "{normal}");
    assert!((0.125..0.2).contains(&serious), "{serious}");
}

#[test]
fn a_character_foe_that_moves_has_a_velocity_to_be_led_by() {
    let (mut world, ids) = world_of(&[
        puppet(1, Vec3::ZERO, EVIL),
        puppet(2, Vec3::new(20.0, 0.0, 0.0), GOOD),
    ]);
    let (evil, good) = (ids[0], ids[1]);
    run(&mut world, NOWHERE, 2);
    assert_eq!(world.puppet(good).unwrap().velocity, Vec3::ZERO);
    // Moved by 0.1 m over one 1/60 s tick: 6 m/s.
    world.puppet_mut(good).unwrap().position.x += 0.1;
    run(&mut world, NOWHERE, 1);
    let velocity = world.puppet(good).unwrap().velocity;
    assert!((velocity.x - 6.0).abs() < 1e-3, "{velocity:?}");
    // It stands still again, and a jump (a teleport) is no speed.
    run(&mut world, NOWHERE, 1);
    assert_eq!(world.puppet(good).unwrap().velocity, Vec3::ZERO);
    world.puppet_mut(good).unwrap().position.x += 500.0;
    run(&mut world, NOWHERE, 1);
    assert_eq!(world.puppet(good).unwrap().velocity, Vec3::ZERO);
    let _ = evil;
}

#[test]
fn a_shot_at_a_character_foe_is_given_its_velocity() {
    let (mut world, ids) = world_of(&[
        puppet(1, Vec3::ZERO, EVIL),
        puppet(2, Vec3::new(20.0, 0.0, 0.0), GOOD),
    ]);
    run(&mut world, NOWHERE, REACTION);
    let (evil, good) = (ids[0], ids[1]);
    world.puppet_mut(good).unwrap().velocity = Vec3::new(0.0, 0.0, 4.0);
    match world.attack_target(evil) {
        AttackTarget::Puppet { velocity, .. } => assert_eq!(velocity, Vec3::new(0.0, 0.0, 4.0)),
        other => panic!("{other:?}"),
    }
}

/// Co-op: after an attack the puppet with `fad_fAutoChangeFoeChance` turns to the other player
/// who is about as near; with chance 0 it stays.
#[test]
fn after_an_attack_the_other_player_is_taken_by_chance() {
    for (chance, expected) in [(0.0, 0), (2.0, 1)] {
        let (mut world, ids) = world_of(&[puppet(1, Vec3::ZERO, EVIL)]);
        let mut cb = crate::behavior::tests::sample_behavior();
        cb.auto_change_foe_chance = chance;
        let puppet = world.puppet_mut(ids[0]).unwrap();
        puppet.brain = Some(crate::brain::PuppetBrain {
            def: std::sync::Arc::new(crate::behavior::CompiledBehavior::compile(&cb).unwrap()),
            attacks: crate::enemy_attacks::AttackTables::default(),
        });
        let players = [Vec3::new(0.0, 1.0, -20.0), Vec3::new(15.0, 1.0, -20.0)];
        let roster = world.foe_roster(&players, 1.0);
        let puppet = world.puppet_mut(ids[0]).unwrap();
        puppet.blackboard.foe = Some(Foe::Player(0));
        super::try_other_foe(
            puppet,
            &roster,
            &AiProfile::default().perception(),
            &QueryWorld::new(),
            Vec3::new(0.0, 1.0, 0.0),
            1.0,
        );
        assert_eq!(foe(&world, ids[0]), Some(Foe::Player(expected)), "{chance}");
    }
}

/// T09-322: a puppet with a real behaviour (so its foe manager sleeps between looks).
fn with_brain(world: &mut GameplayWorld, id: EntityId) {
    let cb = crate::behavior::tests::sample_behavior();
    world.puppet_mut(id).unwrap().brain = Some(crate::brain::PuppetBrain {
        def: std::sync::Arc::new(crate::behavior::CompiledBehavior::compile(&cb).unwrap()),
        attacks: crate::enemy_attacks::AttackTables::default(),
    });
}

/// T09-322: the player a puppet hunts goes (died, left, out of lives: the list the AI is given
/// shrinks); a puppet asleep between two looks takes the player left on the very next tick, and no
/// `AllFoesDied` is raised while a player is left.
#[test]
fn a_puppet_whose_player_went_takes_the_next_one_at_once_even_asleep() {
    let (mut world, ids) = world_of(&[puppet(1, Vec3::ZERO, EVIL)]);
    let id = ids[0];
    with_brain(&mut world, id);
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let both = [Vec3::new(0.0, 1.0, -6.0), Vec3::new(4.0, 1.0, -6.0)];
    let mut at = 0.0;
    while foe(&world, id).is_none() && at < 5.0 {
        let _ = world.think_ai(&physics, &both, &profile, 1.0 / 60.0);
        at += 1.0 / 60.0;
    }
    assert!(foe(&world, id).is_some_and(Foe::is_player), "a player foe");
    // Hold the foe on the second player and let the manager sleep.
    world.puppet_mut(id).unwrap().blackboard.foe = Some(Foe::Player(1));
    world.puppet_mut(id).unwrap().foes.look_at = Some(1.0e6);
    // The second player is gone from the list; the first stays (and is index 0 still).
    world.remap_foe_players(|i| (i == 0).then_some(0));
    let _ = world.think_ai(&physics, &both[..1], &profile, 1.0 / 60.0);
    assert_eq!(foe(&world, id), Some(Foe::Player(0)), "the next player");
    assert!(!world.puppet(id).unwrap().moments.foes_died_pending());
}

/// T09-322: the first player of a team went and the second is the only one left: indexes shift, the
/// foe follows its player; and with nobody left the puppet has no foe (the death of the last player
/// is `player_died`).
#[test]
fn the_foe_follows_its_player_when_the_list_shifts() {
    let (mut world, ids) = world_of(&[puppet(1, Vec3::ZERO, EVIL)]);
    let id = ids[0];
    with_brain(&mut world, id);
    world.puppet_mut(id).unwrap().blackboard.foe = Some(Foe::Player(1));
    world.remap_foe_players(|i| i.checked_sub(1));
    assert_eq!(foe(&world, id), Some(Foe::Player(0)));
    world.remap_foe_players(|_| None);
    assert_eq!(foe(&world, id), None);
    assert!(!world.puppet(id).unwrap().moments.foes_died_pending());
    world.player_died();
    assert!(
        !world.puppet(id).unwrap().moments.foes_died_pending(),
        "no foe, nobody to see die"
    );
}

#[test]
fn a_puppet_hurts_its_own_class_only_with_an_explosion() {
    let of = |record: Record, file: &str| {
        record.member(
            "SPuppetEntity",
            "en_pppPuppetParams",
            RecordValue::File(format!("Databases/Puppets/{file}.ep")),
        )
    };
    let (mut world, ids) = world_of(&[
        of(puppet(1, Vec3::ZERO, EVIL), "Kleer"),
        of(puppet(2, Vec3::new(20.0, 0.0, 0.0), EVIL), "Kleer"),
        of(puppet(3, Vec3::new(-20.0, 0.0, 0.0), EVIL), "Rhino"),
    ]);
    let (first, second, rhino) = (ids[0], ids[1], ids[2]);
    let hit = |world: &GameplayWorld, dealer: EntityId, damage_type| DamageHit {
        impulse: None,
        amount: 1.0,
        damage_type,
        dealer: world.puppet(dealer).unwrap().target_id(),
        direction: Vec3::X,
        point: Vec3::ZERO,
    };
    let health = |world: &GameplayWorld| world.puppet(first).unwrap().health;

    let bone = hit(&world, second, DamageType::Cutting);
    world.puppet_mut(first).unwrap().receive_damage(bone);
    assert!((health(&world) - 100.0).abs() < 1e-3);

    let blast = hit(&world, second, DamageType::Explosion);
    world.puppet_mut(first).unwrap().receive_damage(blast);
    let after = health(&world);
    assert!(after < 100.0);

    let horn = hit(&world, rhino, DamageType::Cutting);
    world.puppet_mut(first).unwrap().receive_damage(horn);
    assert!(health(&world) < after);

    // A spawner's copy is of its template's class too.
    let template = of(puppet(4, Vec3::ZERO, EVIL), "Kleer");
    let spawned = world
        .spawn_copy(&template, Vec3::new(5.0, 0.0, 0.0), [0.0, 0.0, 0.0, 1.0])
        .unwrap();
    let before = health(&world);
    let bone = hit(&world, spawned, DamageType::Cutting);
    world.puppet_mut(first).unwrap().receive_damage(bone);
    assert!((health(&world) - before).abs() < 1e-3);
}

/// Seat 0 is dead: the list the AI is given holds seat 1 alone, at index 0.
fn only_seat_one(world: &mut GameplayWorld) {
    world.set_ai_player_slots(vec![1]);
}

#[test]
fn hunting_a_player_by_name_takes_his_place_in_the_list_not_his_seat() {
    let (mut world, ids) = world_of(&[puppet(1, Vec3::ZERO, EVIL)]);
    only_seat_one(&mut world);
    let prey = [MacroValue::Entity(player_entity_id(1))];
    command(&mut world, ids[0], "HuntFoe", &prey);
    assert_eq!(foe(&world, ids[0]), Some(Foe::Player(0)));
}

#[test]
fn a_hunt_for_a_player_who_is_not_there_takes_nobody() {
    let (mut world, ids) = world_of(&[puppet(1, Vec3::ZERO, EVIL)]);
    only_seat_one(&mut world);
    let prey = [MacroValue::Entity(player_entity_id(0))];
    command(&mut world, ids[0], "HuntFoe", &prey);
    assert_eq!(foe(&world, ids[0]), None);
}

#[test]
fn damage_by_a_player_turns_the_puppet_on_that_seat() {
    let (mut world, ids) = world_of(&[puppet(1, Vec3::ZERO, EVIL)]);
    let players = [Vec3::new(0.0, 1.0, 300.0), Vec3::new(0.0, 1.0, 200.0)];
    world.set_ai_player_slots(vec![0, 1]);
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    for _ in 0..3 {
        let _ = world.think_ai(&physics, &players, &profile, 1.0 / 60.0);
    }
    world.set_acting_slot(1);
    world.puppet_mut(ids[0]).unwrap().receive_damage(DamageHit {
        amount: 5.0,
        damage_type: DamageType::Bullet,
        dealer: crate::play::PLAYER_TARGET,
        impulse: None,
        direction: Vec3::Z,
        point: Vec3::ZERO,
    });
    world.set_acting_slot(0);
    let _ = world.think_ai(&physics, &players, &profile, 1.0 / 60.0);
    assert_eq!(foe(&world, ids[0]), Some(Foe::Player(1)));
}

#[test]
fn the_body_a_puppet_keeps_out_of_is_its_player_s_not_the_dead_seat_s() {
    let (mut world, ids) = world_of(&[puppet(1, Vec3::ZERO, EVIL)]);
    only_seat_one(&mut world);
    // Seat 0 died right beside the puppet; its last hull is still kept.
    let dead = PlayerHull::standing(Vec3::new(0.3, 0.0, 0.0));
    world.set_player_hull(0, dead);
    world.set_player_hull(1, PlayerHull::standing(Vec3::new(0.0, 0.0, 30.0)));
    run(&mut world, Vec3::new(0.0, 1.6, 30.0), REACTION);
    let at = world.puppet(ids[0]).unwrap().position;
    assert!(at.x.abs() < 0.05, "pushed by the dead seat: {at:?}");
}

#[test]
fn a_script_that_asks_for_the_foe_is_told_its_seat() {
    let (mut world, ids) = world_of(&[puppet(1, Vec3::ZERO, EVIL)]);
    only_seat_one(&mut world);
    let prey = [MacroValue::Entity(player_entity_id(1))];
    command(&mut world, ids[0], "HuntFoe", &prey);
    let target = MacroValue::Entity(ids[0]);
    let told = world.boss_call(&target, "macGetFoe", &[]);
    assert_eq!(told, Some(MacroValue::Entity(player_entity_id(1))));
}

#[test]
fn a_foe_that_only_moved_in_the_list_is_no_new_foe() {
    let (mut world, ids) = world_of(&[puppet(1, Vec3::ZERO, EVIL)]);
    with_brain(&mut world, ids[0]);
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let players = [Vec3::new(0.0, 1.0, 5000.0), Vec3::new(0.0, 1.0, 10.0)];
    for _ in 0..REACTION {
        let _ = world.think_ai(&physics, &players, &profile, 1.0 / 60.0);
    }
    assert_eq!(foe(&world, ids[0]), Some(Foe::Player(1)));
    assert_eq!(
        world.puppet(ids[0]).unwrap().moments.known_foe(),
        Some(Foe::Player(1))
    );
    world.remap_foe_players(|i| i.checked_sub(1));
    let puppet = world.puppet(ids[0]).unwrap();
    assert_eq!(puppet.moments.known_foe(), puppet.blackboard.foe);
}

#[test]
fn a_shot_is_heard_as_the_shooter_s_not_seat_zero_s() {
    let mut world = GameplayWorld::new();
    world.set_ai_player_slots(vec![0, 1]);
    world.set_acting_slot(1);
    world.emit_player_shot(Vec3::ZERO);
    let about = format!("{:?}", world.threat_sounds[0].about);
    assert_eq!(about, "Foe(Player(1))");
}
