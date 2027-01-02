use std::sync::Arc;

use ss2_core::math::Vec3;
use ss2_sim::{EntityId, Record, RecordValue, Transform};
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use crate::campaign::PlayerCarry;
use crate::chapter_start::PlayerBoot;
use crate::damage::{Damage, Dealer};
use crate::play::{PLAYER_TARGET, PlayInput, PlaySession};
use crate::projectile::{DamageHit, DamageTarget, DamageType};
use crate::rules::GameMode;

const DT: f32 = 1.0 / 60.0;

fn record(id: u32, class: &str, at: Vec3) -> Record {
    Record {
        placement: Some(Transform::from_translation([at.x, at.y, at.z])),
        ..Record::new(id, class)
    }
    .member("CEntityProperties", "4", RecordValue::Text(class.into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
}

/// A room with a chain of two chapters, the second one 3 m to the side and 1 m up in the air,
/// an enemy, an extra life and an armour item; and the ids of the second chapter and the enemy.
fn level() -> (PlaySession, EntityId, EntityId) {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut s = PlaySession::new(room, physics);
    let start = s.scene().start().position;
    let chapter = |id, at, health| {
        record(id, "CChapterInfoEntity", at)
            .member(
                "CChapterInfoEntity",
                "en_slHealth",
                RecordValue::Int(health),
            )
            .member("CChapterInfoEntity", "en_slArmor", RecordValue::Int(0))
    };
    let enemy = record(
        30,
        "SLeggedCharacterEntity",
        start + Vec3::new(-6.0, 0.0, -6.0),
    )
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1));
    let report = s.gameplay.spawn_records(&[
        Record::new(1, "CWorldInfoEntity").member(
            "CWorldInfoEntity",
            "2",
            RecordValue::Ref(Some(10)),
        ),
        chapter(10, start, 100).member("CChapterInfoEntity", "2", RecordValue::Ref(Some(11))),
        chapter(11, start + Vec3::new(3.0, 1.0, 0.0), 70),
        enemy,
        record(40, "SLifeItemEntity", start + Vec3::Y),
        record(41, "SArmorItemMEntity", start + Vec3::Y),
    ]);
    let id = |i: usize| report.entities[i].1.expect("spawned");
    (s, id(2), id(3))
}

fn carry(weapon: &str) -> PlayerCarry {
    let mut carry = PlayerCarry::default();
    carry.weapons.insert(weapon.into(), Default::default());
    carry
}

fn kill_player(s: &mut PlaySession) {
    s.apply_damage_to_player(Damage {
        amount: 1.0e6,
        damage_type: DamageType::Unset,
        dealer: Dealer::World,
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    });
    s.update(&PlayInput::default(), DT);
}

fn kill(s: &mut PlaySession, enemy: EntityId) {
    s.gameplay
        .puppet_mut(enemy)
        .expect("alive")
        .receive_damage(DamageHit {
            impulse: None,
            amount: 1.0e9,
            damage_type: DamageType::Piercing,
            dealer: PLAYER_TARGET,
            direction: Vec3::ZERO,
            point: Vec3::ZERO,
        });
    let _ = s.gameplay.sync_deaths();
}

#[test]
fn a_death_puts_the_level_back_to_the_start_of_the_current_chapter() {
    let (mut s, second, enemy) = level();
    let floor = s.scene().start().position.y;
    s.update(&PlayInput::default(), DT);
    assert!(s.checkpoint_wants_carry(), "the first chapter has begun");
    s.set_checkpoint_carry(carry("1"));
    assert!(s.gameplay.activate_chapter(second));
    s.update(&PlayInput::default(), DT);
    assert!(s.checkpoint_wants_carry(), "and the second");
    s.set_checkpoint_carry(carry("2"));
    s.set_checkpoint_carry(carry("3"));

    // Since: the enemy dies and both items are taken.
    kill(&mut s, enemy);
    s.teleport(s.scene().start().position);
    assert_eq!(s.collect_pickups(None).len(), 2);
    assert_eq!(s.gameplay.item_count(), 0);
    let lives = s.game_mode().lives_left();
    let score = s.game_mode().score();
    let roster = s.gameplay.roster_serial();

    kill_player(&mut s);

    assert_eq!(s.deaths(), 1);
    assert!(s.take_restored() && !s.take_restored());
    assert!(s.gameplay.puppet(enemy).is_some(), "the enemy is back");
    assert_eq!(s.gameplay.puppet_count(), 1);
    assert!(s.gameplay.roster_serial() > roster, "to be drawn again");
    assert_eq!(s.gameplay.current_chapter(), Some(second));
    assert_eq!(s.gameplay.item_count(), 1, "the armour, not the extra life");
    assert_eq!((s.health(), s.armor()), (70.0, 0.0));
    let at = s.feet();
    assert!(
        (at.x - s.scene().start().position.x - 3.0).abs() < 1e-3 && (at.y - floor).abs() < 0.1,
        "on the ground under the second chapter, not {at:?}"
    );
    assert_eq!(s.game_mode().score(), score, "the score stays");
    assert!(s.game_mode().lives_left() < lives, "the life is gone");
    assert_eq!(s.take_boot(), Some(PlayerBoot::Respawn));
    let given = s.boot_inventory(PlayerBoot::Respawn, &carry("9")).unwrap();
    assert!(given.weapons.contains_key("2") && !given.weapons.contains_key("9"));
    assert!(!s.checkpoint_wants_carry(), "the same chapter");

    // And again: the copy is not used up.
    kill(&mut s, enemy);
    kill_player(&mut s);
    assert_eq!(s.gameplay.puppet_count(), 1);
    assert_eq!(s.gameplay.item_count(), 1);
}

/// T09-834: in a team a death takes no weapon: what the player holds stays, and what another
/// player (the host, whose inventory the chapter save keeps) held is not handed out.
#[test]
fn a_team_respawn_keeps_the_weapons_the_player_holds() {
    let (mut s, _, _) = level();
    assert!(s.seat_player(crate::coop::PlayerSlot(1), "Client"));
    s.update(&PlayInput::default(), DT);
    s.set_checkpoint_carry(carry("2"));
    let given = s.boot_inventory(PlayerBoot::Respawn, &carry("9")).unwrap();
    assert!(given.weapons.contains_key("9"), "{given:?}");
    assert!(!given.weapons.contains_key("2"), "{given:?}");
}

/// T09-835: a restart gives every player of a team his own inventory back, also from a saved game.
#[test]
fn a_team_restart_gives_each_player_his_own_inventory() {
    use crate::coop::PlayerSlot;
    let (mut s, _, _) = level();
    let (mut loaded, _, _) = level();
    assert!(s.seat_player(PlayerSlot(1), "Client"));
    s.update(&PlayInput::default(), DT);
    s.set_checkpoint_carry(carry("2"));
    assert!(s.checkpoint_wants_team());
    let mut client = carry("5");
    client.health = 40;
    s.set_checkpoint_team(vec![("Client".into(), client)]);
    assert!(!s.checkpoint_wants_team());
    loaded
        .load_state(&s.save_state().expect("encodes"))
        .expect("loads");
    assert!(loaded.seat_player(PlayerSlot(1), "Client"));
    for s in [&mut s, &mut loaded] {
        assert!(s.restart_chapter());
        let host = s.boot_inventory(PlayerBoot::Restart, &carry("9")).unwrap();
        assert!(host.weapons.contains_key("2"), "{host:?}");
        let client = s
            .boot_inventory_of(PlayerSlot(1), PlayerBoot::Restart, &carry("9"))
            .unwrap();
        assert!(client.weapons.contains_key("5"), "{client:?}");
        assert!(!client.weapons.contains_key("2"), "{client:?}");
        let health = s.as_seat(PlayerSlot(1), |s| s.health());
        assert_eq!(health, Some(40.0));
    }
    // One whose inventory is made after the chapter began is kept from then, once.
    assert!(s.seat_player(PlayerSlot(3), "Slow"));
    s.add_checkpoint_seat("Slow", carry("7"));
    s.add_checkpoint_seat("Slow", carry("8"));
    s.add_checkpoint_seat("Client", carry("8"));
    for (slot, weapon) in [(3, "7"), (1, "5")] {
        let given = s
            .boot_inventory_of(PlayerSlot(slot), PlayerBoot::Restart, &carry("9"))
            .unwrap();
        assert!(given.weapons.contains_key(weapon), "{given:?}");
        assert!(!given.weapons.contains_key("8"), "{given:?}");
    }
    // T08-205: many names that come and go push out neither of those who are here.
    for n in 0..100 {
        s.add_checkpoint_seat(&format!("Passer-by {n}"), carry("8"));
    }
    assert!(s.checkpoint.as_ref().unwrap().seat_carry.len() <= 32);
    for (slot, weapon) in [(3, "7"), (1, "5")] {
        let kept = s.saved_carry(PlayerSlot(slot)).unwrap();
        assert!(kept.weapons.contains_key(weapon), "{kept:?}");
    }
    // One who was not there when the chapter began is not handed the host's.
    assert!(s.seat_player(PlayerSlot(2), "Late"));
    let late = s
        .boot_inventory_of(PlayerSlot(2), PlayerBoot::Restart, &carry("9"))
        .unwrap();
    assert_eq!(Some(late), s.join_inventory());
}

/// T09-834: who joins gets the current chapter's loadout with the earlier chapters' weapons.
#[test]
fn a_player_who_joins_gets_the_current_chapter_and_the_earlier_weapons() {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut s = PlaySession::new(room, physics);
    let at = s.scene().start().position;
    let chapter = |id, health, weapon: u32| {
        record(id, "CChapterInfoEntity", at)
            .member(
                "CChapterInfoEntity",
                "en_slHealth",
                RecordValue::Int(health),
            )
            .member(
                "CChapterInfoEntity",
                "en_ulWeaponsAddedToPlayer",
                RecordValue::Int((1 << weapon).into()),
            )
    };
    let report = s.gameplay.spawn_records(&[
        Record::new(1, "CWorldInfoEntity").member(
            "CWorldInfoEntity",
            "2",
            RecordValue::Ref(Some(10)),
        ),
        chapter(10, 100, 2).member("CChapterInfoEntity", "2", RecordValue::Ref(Some(11))),
        chapter(11, 70, 6),
        // A weapon that lay in the first chapter counts too.
        record(20, "SUziItemEntity", at + Vec3::X * 20.0).member(
            "SBaseEntity",
            "1",
            RecordValue::Ref(Some(10)),
        ),
    ]);
    let second = report.entities[2].1.expect("spawned");
    let first = s.join_inventory().expect("a chapter");
    assert!(!first.weapons.contains_key("6"), "{first:?}");
    // A level asked to start at the second chapter, before any script runs.
    assert!(s.gameplay.set_start_chapter(second));
    let own = s.join_inventory().expect("a chapter");
    assert!(own.weapons.contains_key("2"), "{own:?}");
    s.update(&PlayInput::default(), DT);
    let joined = s.join_inventory().expect("a chapter");
    assert_eq!(joined.health, 70);
    for weapon in ["2", "4", "6"] {
        assert!(joined.weapons.contains_key(weapon), "{weapon}: {joined:?}");
    }
    assert_eq!(
        s.gameplay.earlier_chapter_weapons(),
        1 << 2 | 1 << 4,
        "the chapter before and its Uzi"
    );
    // T09-933: one who comes back has that too, and what he held; in the chapter he left, the same one in hand.
    let held = PlayerCarry {
        health: 5,
        weapons: [("9".to_owned(), 1)].into(),
        preferred_weapon: Some("9".into()),
        ..PlayerCarry::default()
    };
    for left in [None, Some(second)] {
        let back = s.return_inventory(&held, left).expect("a chapter");
        assert_eq!(back.health, 70);
        for weapon in ["2", "4", "6", "9"] {
            assert!(back.weapons.contains_key(weapon), "{weapon}: {back:?}");
        }
        if left.is_some() {
            assert_eq!(back.preferred_weapon.as_deref(), Some("9"));
        }
    }
}

/// T09-933: a chapter that takes the weapons takes them from who comes to it, not from who only was away for a while.
#[test]
fn a_chapter_takes_the_weapons_of_who_comes_back_once() {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut s = PlaySession::new(room, physics);
    let at = s.scene().start().position;
    let report = s.gameplay.spawn_records(&[
        Record::new(1, "CWorldInfoEntity").member(
            "CWorldInfoEntity",
            "2",
            RecordValue::Ref(Some(10)),
        ),
        record(10, "CChapterInfoEntity", at).member(
            "CChapterInfoEntity",
            "10",
            RecordValue::Int(1),
        ),
    ]);
    let chapter = report.entities[1].1.expect("spawned");
    s.update(&PlayInput::default(), DT);
    assert!(s.gameplay.current_chapter_start().unwrap().lose_weapons);
    let held = carry("9");
    let kept = |left| {
        let back = s.return_inventory(&held, left).expect("a chapter");
        back.weapons.contains_key("9")
    };
    assert!(!kept(None), "he comes from the level before");
    assert!(kept(Some(chapter)), "he was here");
}

/// The two-chapter level with the second chapter current, its enemy dead, and that chapter's
/// placement.
fn second_chapter_begun() -> (PlaySession, EntityId, Vec3) {
    let (mut s, second, enemy) = level();
    s.update(&PlayInput::default(), DT);
    assert!(s.gameplay.activate_chapter(second));
    s.update(&PlayInput::default(), DT);
    kill(&mut s, enemy);
    let place = s.scene().start().position + Vec3::new(3.0, 1.0, 0.0);
    (s, enemy, place)
}

/// T09-794: out of the level's enemy heights the player is put back over the current chapter's
/// place, with no death and no reset of the world.
#[test]
fn a_player_out_of_the_enemy_heights_is_put_back_over_the_chapters_place() {
    for y in [-151.0, 500.0, -1.0e6] {
        let (mut s, enemy, place) = second_chapter_begun();
        let lives = s.game_mode().lives_left();
        s.teleport(Vec3::new(20.0, y, 20.0));
        s.look_at(s.camera().position + Vec3::X);
        s.update(&PlayInput::default(), DT);
        let back = place + Vec3::Y * 0.5;
        assert!((s.feet() - back).length() < 1e-3, "{y}: {}", s.feet());
        let forward = s.camera().forward();
        assert!(
            forward.dot(Vec3::NEG_Z) > 0.999,
            "faces as the chapter: {forward}"
        );
        assert_eq!((s.deaths(), s.respawns()), (0, 0), "{y}");
        assert_eq!(s.game_mode().lives_left(), lives, "{y}");
        assert!(
            s.gameplay.puppet(enemy).is_none_or(|p| !p.present()),
            "the world is not reset"
        );
    }
}

/// T09-794: the level's own heights count, not only -150 and 180.
#[test]
fn the_levels_own_heights_put_the_player_back() {
    let (mut s, _, place) = second_chapter_begun();
    s.gameplay.set_enemy_heights(Some(-50), None);
    s.teleport(Vec3::new(20.0, -60.0, 20.0));
    s.update(&PlayInput::default(), DT);
    assert!(
        (s.feet() - place - Vec3::Y * 0.5).length() < 1e-3,
        "{}",
        s.feet()
    );
}

/// T09-794: the net 100 m under the level is not the original's: inside the heights the player
/// only falls.
#[test]
fn a_fall_inside_the_heights_goes_on() {
    let (mut s, _, _) = second_chapter_begun();
    s.teleport(Vec3::new(20.0, -130.0, 20.0));
    s.update(&PlayInput::default(), DT);
    assert!(s.feet().y < -129.0, "{}", s.feet());
    assert_eq!((s.deaths(), s.respawns()), (0, 0));
}

/// T09-794: a dead player is not moved.
#[test]
fn a_dead_player_is_not_put_back() {
    let (mut s, _, _) = second_chapter_begun();
    s.set_respawn_on_fire(true);
    kill_player(&mut s);
    s.teleport(Vec3::new(20.0, -200.0, 20.0));
    s.update(&PlayInput::default(), DT);
    assert!(s.feet().y < -150.0, "{}", s.feet());
    assert_eq!(s.deaths(), 1);
}

#[test]
fn restarting_the_chapter_rebuilds_the_player_and_brings_everything_back() {
    let (mut s, second, enemy) = level();
    s.update(&PlayInput::default(), DT);
    s.set_checkpoint_carry(carry("1"));
    assert!(s.gameplay.activate_chapter(second));
    s.update(&PlayInput::default(), DT);
    let mut saved = carry("2");
    (saved.health, saved.armor) = (55, 20);
    s.set_checkpoint_carry(saved.clone());
    let lives = s.game_mode().lives_state();
    let score = s.game_mode().score();

    // Since: the enemy dies, both items are taken, points are made and the health is down.
    let started = s.chapter_statistics().0;
    s.play_time += 100.0;
    kill(&mut s, enemy);
    s.teleport(s.scene().start().position);
    assert_eq!(s.collect_pickups(None).len(), 2);
    s.game_mode_mut().add_score(500);
    s.game_mode_mut().set_lives_state(0, false);
    s.apply_damage_to_player(Damage {
        amount: 30.0,
        damage_type: DamageType::Unset,
        dealer: Dealer::World,
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    });

    assert!(s.restart_chapter());

    assert!(s.take_restored());
    assert!(s.gameplay.puppet(enemy).is_some(), "the enemy is back");
    assert_eq!(s.gameplay.item_count(), 2, "the treasure too");
    assert_eq!(s.gameplay.current_chapter(), Some(second));
    assert_eq!((s.health(), s.armor()), (55.0, 20.0), "the saved player");
    assert_eq!(s.game_mode().lives_state(), lives);
    assert_eq!(s.game_mode().score(), score);
    assert_eq!(s.level_statistics(0).playing_seconds, started);
    assert_eq!(s.deaths(), 0, "no death was counted");
    assert_eq!(s.take_boot(), Some(PlayerBoot::Restart));
    let given = s.boot_inventory(PlayerBoot::Restart, &carry("9")).unwrap();
    assert_eq!(given, saved, "the weapons are the saved ones");

    // A death afterwards still puts the treasure taken after the restart out of play.
    s.teleport(s.scene().start().position);
    assert_eq!(s.collect_pickups(None).len(), 2);
    kill_player(&mut s);
    assert_eq!(s.gameplay.item_count(), 1);
}

/// T09-771: a checkpoint of a save from before the score was kept does not zero it on a restart.
#[test]
fn restarting_from_an_old_save_leaves_the_score_alone() {
    let (mut s, _, _) = level();
    s.update(&PlayInput::default(), DT);
    s.game_mode_mut().add_score(500);
    let score = s.game_mode().score();
    s.checkpoint.as_mut().expect("a checkpoint").score = None;
    assert!(s.restart_chapter());
    assert_eq!(s.game_mode().score(), score);
}

/// T09-241: a client's session is reset after the host restarts the chapter: the host's world epoch grows, the
/// `ChapterRestored` event is sent, and the client's world is made again from its own copy of the level.
#[test]
fn a_client_is_reset_after_the_host_restarts_the_chapter() {
    use crate::coop::{CoopReplica, PlayerSlot};
    use crate::play::coop_replication::{NetEvent, apply_snapshot, encode_snapshot_budgeted};

    let (mut host, _, enemy) = level();
    let (mut client, _, _) = level();
    client.become_replica(PlayerSlot(1));
    host.update(&PlayInput::default(), DT);
    host.set_checkpoint_carry(carry("1"));
    assert!(host.seat_player(PlayerSlot(1), "Client"));
    host.step_seats(&[], DT);
    let _ = crate::play::coop_replication::take_events(&mut host);

    apply_snapshot(
        &mut client,
        1,
        0,
        &encode_snapshot_budgeted(&host, PlayerSlot(1)),
    );
    // The enemy dies on the host and so on the client.
    kill(&mut host, enemy);
    host.update(&PlayInput::default(), DT);
    apply_snapshot(
        &mut client,
        2,
        0,
        &encode_snapshot_budgeted(&host, PlayerSlot(1)),
    );
    assert!(client.gameplay.puppet(enemy).is_none());
    let epoch = host.world_epoch();

    assert!(host.restart_chapter(), "the host restarts");
    assert!(!client.restart_chapter(), "a client never does");
    assert_ne!(host.world_epoch(), epoch);
    let told: Vec<_> = crate::play::coop_replication::take_events(&mut host)
        .iter()
        .filter_map(|e| NetEvent::decode(e))
        .collect();
    assert!(
        told.iter()
            .any(|e| matches!(e, NetEvent::ChapterRestored { .. })),
        "the clients are told, got {told:?}"
    );
    apply_snapshot(
        &mut client,
        3,
        0,
        &encode_snapshot_budgeted(&host, PlayerSlot(1)),
    );
    assert!(
        client.gameplay.puppet(enemy).is_some(),
        "the client's world is the chapter's again"
    );
    assert!(client.take_restored());
}

/// T12-027: the same for a client whose connection was down while the host restarted: he is still in the same game, and
/// without the world made again the enemies that had died were there on the host alone, unseen by him.
#[test]
fn a_client_that_was_away_during_the_restart_is_reset_when_he_is_back() {
    use crate::coop::{CoopReplica, PlayerSlot};
    use crate::play::coop_replication::{apply_snapshot, encode_snapshot_budgeted};

    let (mut host, _, enemy) = level();
    let (mut client, _, _) = level();
    client.become_replica(PlayerSlot(1));
    host.update(&PlayInput::default(), DT);
    host.set_checkpoint_carry(carry("1"));
    assert!(host.seat_player(PlayerSlot(1), "Client"));
    host.step_seats(&[], DT);
    let mut tick = 0;
    let mut show = |host: &PlaySession, client: &mut PlaySession| {
        tick += 1;
        apply_snapshot(
            client,
            tick,
            0,
            &encode_snapshot_budgeted(host, PlayerSlot(1)),
        );
    };
    show(&host, &mut client);
    kill(&mut host, enemy);
    host.update(&PlayInput::default(), DT);
    show(&host, &mut client);
    assert!(client.gameplay.puppet(enemy).is_none());

    assert!(host.restart_chapter());
    // The seat won back: the same session is a replica again.
    client.become_replica(PlayerSlot(1));
    show(&host, &mut client);
    assert!(
        client.gameplay.puppet(enemy).is_some(),
        "he sees the enemy that is there"
    );
    assert!(client.take_restored());

    // Back once more with nothing changed: his world stays as it is.
    client.become_replica(PlayerSlot(1));
    show(&host, &mut client);
    assert!(!client.take_restored());
    // The host's program was started again meanwhile: its count is lower than the one he knew.
    let (mut anew, _, _) = level();
    anew.update(&PlayInput::default(), DT);
    assert!(anew.seat_player(PlayerSlot(1), "Client"));
    anew.step_seats(&[], DT);
    client.become_replica(PlayerSlot(1));
    show(&anew, &mut client);
    assert!(client.take_restored());
}

/// T09-772: `macResetWorldToCurrentChapter` (the Pyramid's arena in co-op) restarts the chapter.
#[test]
fn a_script_can_reset_the_world_to_the_current_chapter() {
    let (mut s, second, enemy) = level();
    s.update(&PlayInput::default(), DT);
    assert!(s.gameplay.activate_chapter(second));
    s.update(&PlayInput::default(), DT);
    kill(&mut s, enemy);
    assert!(s.gameplay.puppet(enemy).is_none_or(|p| !p.alive));

    s.gameplay.ask_world_reset_for_test();
    s.update(&PlayInput::default(), DT);

    assert!(s.take_restored());
    assert!(s.gameplay.puppet(enemy).is_some(), "the enemy is back");
    assert_eq!(s.gameplay.current_chapter(), Some(second));
    assert_eq!(s.deaths(), 0);
}

#[test]
fn the_scripts_of_a_chapter_find_the_player_again_after_a_death() {
    use crate::macros::MacroValue;
    use ss2_sim::wld_macro::{
        BoolExpr, MacroBlock, MacroFunction, MacroProgram, MacroStatement, ObjExpr,
    };
    let (mut s, _, _) = level();
    let world_info = s.gameplay.entities_of_class("CWorldInfoEntity")[0];
    // `Players = WorldInfo.GetAllPlayersInRange()` as the first thing the script does.
    let program = Arc::new(MacroProgram {
        functions: vec![MacroFunction {
            name: "Main".into(),
            class: String::new(),
            body: MacroBlock {
                id: 0,
                statements: vec![
                    MacroStatement::Assign {
                        var: "Players".into(),
                        value: ObjExpr::Call {
                            object: Some(Box::new(ObjExpr::Var("WorldInfo".into()))),
                            name: "GetAllPlayersInRange".into(),
                            args: vec![],
                        },
                    },
                    MacroStatement::Wait(BoolExpr::False),
                ],
            },
            handlers: vec![],
        }],
    });
    s.gameplay.add_macro_instance(
        world_info,
        program,
        "Main",
        [("WorldInfo".to_string(), MacroValue::Entity(world_info))].into(),
    );
    let found = |s: &PlaySession| match s.gameplay.macros().variable(0, "Players") {
        Some(MacroValue::Entities(v)) => v.len(),
        _ => 0,
    };
    s.update(&PlayInput::default(), DT);
    assert_eq!(found(&s), 1, "at the start of the level");

    s.return_to_chapter(crate::entities::ResetKind::Death);
    assert_eq!(found(&s), 1, "and after a death");
}

/// T09-855: "Restart Chapter" and the team's "Continue Playing" put every player at the chapter,
/// not only the one whose machine asked.
#[test]
fn a_reset_to_the_chapter_brings_the_whole_team_to_its_start() {
    use crate::coop::PlayerSlot;
    for restart in [true, false] {
        let (mut s, _, _) = level();
        assert!(s.seat_player(PlayerSlot(1), "Client"));
        s.update(&PlayInput::default(), DT);
        let away = s.scene().start().position + Vec3::new(-12.0, 0.0, -12.0);
        s.as_seat(PlayerSlot(1), |s| s.teleport(away));
        if restart {
            assert!(s.restart_chapter());
        } else {
            s.continue_after_game_over();
        }
        let start = s.feet();
        let client = s.as_seat(PlayerSlot(1), |s| s.feet()).expect("seated");
        assert!(
            client.distance(start) < 2.0,
            "restart {restart}: {client} from {start}"
        );
        assert!(client.distance(start) > 0.3, "not on top of each other");
    }
}

/// T09-855: what a seat had of the old world is gone in every seat alike.
#[test]
fn a_restart_takes_the_old_worlds_things_from_every_seat_alike() {
    use crate::coop::PlayerSlot;
    #[derive(serde::Serialize)]
    struct Open {
        held: f32,
        open: std::collections::BTreeMap<u64, f32>,
    }
    let bytes = rmp_serde::to_vec_named(&Open {
        held: 0.5,
        open: [(7, 1.0)].into(),
    })
    .unwrap();
    let grip: crate::solid_bodies::Grip = rmp_serde::from_slice(&bytes).unwrap();
    let (mut s, _, _) = level();
    assert!(s.seat_player(PlayerSlot(1), "Client"));
    s.update(&PlayInput::default(), DT);
    let dirty = |s: &mut PlaySession| {
        s.pickups.add_score(5);
        s.grip = grip.clone();
    };
    dirty(&mut s);
    s.as_seat(PlayerSlot(1), dirty);
    assert!(s.restart_chapter());
    let clean = |s: &mut PlaySession| (s.pickups.score(), s.grip.passes(7));
    assert_eq!(clean(&mut s), (0, false), "the host");
    assert_eq!(
        s.as_seat(PlayerSlot(1), clean),
        Some((0, false)),
        "the client"
    );
}

/// T09-855: the app drops its scope when the level is put back, so the session's view does too.
#[test]
fn a_level_put_back_is_seen_without_the_scope() {
    let (mut s, _, _) = level();
    s.update(&PlayInput::default(), DT);
    s.set_sniper_zoom(0.25, 4.0);
    assert!(s.restart_chapter());
    assert!(s.take_restored());
    assert!(!s.is_zoomed());
}

/// T09-855: "Restart Chapter" is not a level's start: statistics frozen by "Continue Playing"
/// stay frozen, at the chapter's time.
#[test]
fn a_restart_leaves_the_statistics_frozen() {
    let (mut s, _, _) = level();
    for _ in 0..120 {
        s.update(&PlayInput::default(), DT);
    }
    s.game_mode_mut().set_lives_state(0, true);
    s.continue_after_game_over();
    assert!(s.game_mode().frozen_at().is_some_and(|t| t > 1.0));
    assert!(s.restart_chapter());
    assert!(
        s.game_mode().frozen_at().is_some_and(|t| t < 0.5),
        "{:?}",
        s.game_mode().frozen_at()
    );
    // A chapter saved before "Continue Playing" gives lives back: a death takes one, as ever.
    use crate::rules::GameMode as _;
    s.game_mode_mut().set_lives_state(2, false);
    let mut mode = *s.game_mode();
    assert_eq!(mode.on_player_death(), crate::rules::DeathOutcome::Respawn);
    assert_eq!(mode.lives_left(), Some(1));
}

/// T09-855: the host goes on copying its sounds and effects for the clients after the world is made again from the
/// level (a death, a restart) and after a load.
#[test]
fn a_host_still_tells_its_clients_after_a_restart_and_a_load() {
    use crate::coop::PlayerSlot;
    use crate::play::coop_replication::{NetEvent, take_events};

    let (mut host, _, _) = level();
    host.update(&PlayInput::default(), DT);
    host.set_checkpoint_carry(carry("1"));
    assert!(host.seat_player(PlayerSlot(1), "Client"));
    host.step_seats(&[], DT);
    let tells = |host: &mut PlaySession, how: &str| {
        host.step_seats(&[], DT);
        let _ = take_events(host);
        host.gameplay
            .queue_world_sound(crate::world_sounds::WorldSound::Spawned {
                sound: "a.wav".into(),
                position: Vec3::ZERO,
            });
        host.fx.push(crate::combat_fx::CombatFx::CorpseSink(
            crate::combat_fx::CorpseSink {
                position: Vec3::ZERO,
                size: 1.0,
            },
        ));
        assert!(!host.fx.take_tap().is_empty(), "effects, {how}");
        host.step_seats(&[], DT);
        assert!(
            take_events(host)
                .iter()
                .filter_map(|e| NetEvent::decode(e))
                .any(|e| format!("{e:?}").contains("a.wav")),
            "sounds, {how}"
        );
    };
    tells(&mut host, "at first");
    assert!(host.restart_chapter());
    tells(&mut host, "after a restart");
    let state = host.save_state().unwrap();
    host.load_state(&state).unwrap();
    tells(&mut host, "after a load");
}

/// T09-855: the scripts are told that a game with a second player is not a single player one.
#[test]
fn the_scripts_of_a_co_op_game_are_not_told_single_player() {
    let (mut host, _, _) = level();
    host.update(&PlayInput::default(), DT);
    assert!(host.gameplay.is_single_player());
    assert!(host.seat_player(crate::coop::PlayerSlot(1), "Client"));
    host.update(&PlayInput::default(), DT);
    assert!(!host.gameplay.is_single_player());
}

/// T09-855: the chapter is saved while the first seat lies dead and the others play on.
#[test]
fn a_chapter_reached_while_the_first_player_is_dead_is_saved() {
    use crate::coop::PlayerSlot;
    let (mut s, second, _) = level();
    assert!(s.seat_player(PlayerSlot(1), "Client"));
    s.set_respawn_on_fire(true);
    s.update(&PlayInput::default(), DT);
    s.game_mode.set_lives_state(0, false);
    s.spawn_protection = 0.0;
    kill_player(&mut s);
    assert!(s.out_of_lives_in_team());
    assert!(s.gameplay.activate_chapter(second));
    s.update(&PlayInput::default(), DT);
    assert!(
        !s.checkpoint_wants_carry(),
        "a dead player's hands are not asked, nor is the game saved"
    );
    s.spawn_protection = 0.0;
    assert!(s.restart_chapter());
    assert_eq!(s.gameplay.current_chapter(), Some(second));
}

/// T09-950: a chapter that starts while the only player lies dead, or in the very update that kills
/// him, is the one he comes back to, with the weapons he held.
#[test]
fn a_chapter_reached_while_the_only_player_is_dead_is_where_he_comes_back() {
    for same_update in [false, true] {
        let (mut s, second, _) = level();
        s.set_respawn_on_fire(true);
        s.update(&PlayInput::default(), DT);
        s.set_checkpoint_carry(carry("1"));
        if same_update {
            assert!(s.gameplay.activate_chapter(second));
        }
        kill_player(&mut s);
        if !same_update {
            assert!(s.gameplay.activate_chapter(second));
            s.update(&PlayInput::default(), DT);
        }
        assert!(
            !s.checkpoint_wants_carry(),
            "nothing is saved of a dead player"
        );

        s.ask_respawn();
        s.update(&PlayInput::default(), DT);
        assert_eq!(s.gameplay.current_chapter(), Some(second), "{same_update}");
        assert_eq!(s.health(), 70.0, "the second chapter's");
        let given = s.boot_inventory(PlayerBoot::Respawn, &carry("9")).unwrap();
        assert!(given.weapons.contains_key("9"), "{given:?}");
        assert!(s.checkpoint_wants_carry(), "now it is, and the game");
    }
}

/// T09-950: and so is a chapter that starts in the update that answers the fire press.
#[test]
fn a_chapter_that_starts_as_the_player_asks_to_come_back_counts() {
    let (mut s, second, _) = level();
    s.set_respawn_on_fire(true);
    s.update(&PlayInput::default(), DT);
    kill_player(&mut s);
    s.ask_respawn();
    assert!(s.gameplay.activate_chapter(second));
    s.update(&PlayInput::default(), DT);
    assert_eq!(s.gameplay.current_chapter(), Some(second));
}

/// T09-855: a restart gives the host his lives of the chapter's start, a client keeps his own
/// (not the host's), and the board of each is the chapter start's, not the abandoned attempt's.
#[test]
fn a_team_restart_gives_each_player_his_own_lives_and_board() {
    use crate::coop::PlayerSlot;
    let (mut s, second, _) = level();
    assert!(s.seat_player(PlayerSlot(1), "Client"));
    s.update(&PlayInput::default(), DT);
    s.game_mode.set_lives_state(7, false);
    s.as_seat(PlayerSlot(1), |s| s.game_mode.set_lives_state(3, false));
    s.credit_seat(1, 100);
    assert!(s.set_player_name(PlayerSlot(0), "Before"));
    assert!(s.gameplay.activate_chapter(second));
    s.update(&PlayInput::default(), DT);
    // Since: both play on, and a third comes.
    s.game_mode.set_lives_state(5, false);
    s.as_seat(PlayerSlot(1), |s| s.game_mode.set_lives_state(1, false));
    s.credit_seat(0, 40);
    s.credit_seat(1, 50);
    assert!(s.seat_player(PlayerSlot(2), "Late"));
    s.as_seat(PlayerSlot(2), |s| s.game_mode.set_lives_state(0, true));
    s.credit_seat(2, 60);
    assert!(s.set_player_name(PlayerSlot(0), "Renamed"));
    assert!(s.restart_chapter());
    let board = |s: &PlaySession, slot| {
        let stats = s.player_stats(PlayerSlot(slot)).unwrap();
        (stats.kills, stats.score, s.seat_lives(PlayerSlot(slot)))
    };
    assert_eq!(board(&s, 0), (0, 0, (7, false)));
    assert_eq!(board(&s, 1), (1, 100, (1, false)));
    assert_eq!(board(&s, 2), (0, 0, (0, false)));
}

/// T09-855: what a killer dealt a teammate in the world before a restart does not reach him in
/// the new one.
#[test]
fn a_restart_drops_a_killer_s_hits_that_wait_for_a_teammate() {
    use crate::coop::PlayerSlot;
    let (mut s, _, _) = level();
    assert!(s.seat_player(PlayerSlot(1), "Client"));
    s.update(&PlayInput::default(), DT);
    s.killer_hits
        .push((PlayerSlot(1), 1.0e6, DamageType::Unset));
    assert!(s.restart_chapter());
    assert!(s.killer_hits.is_empty());
}

/// when he takes a seat again, under the same name.
#[test]
fn a_save_keeps_each_players_lives_and_board() {
    use crate::coop::PlayerSlot;
    let (mut s, _, _) = level();
    let (mut loaded, _, _) = level();
    let (mut early, _, _) = level();
    assert!(s.seat_player(PlayerSlot(1), "Client"));
    s.update(&PlayInput::default(), DT);
    s.as_seat(PlayerSlot(1), |s| {
        s.game_mode.set_lives_state(1, false);
        s.deaths = 2;
    });
    s.credit_seat(0, 40);
    s.credit_seat(1, 100);
    let bytes = s.save_state().expect("encodes");
    // One who sits there as the save is loaded, and one who comes after.
    assert!(early.seat_player(PlayerSlot(1), "Client"));
    early.load_state(&bytes).expect("loads");
    loaded.load_state(&bytes).expect("loads");
    // Saved again before he is back: still his.
    let again = loaded.save_state().expect("encodes");
    loaded.load_state(&again).expect("loads");
    assert!(loaded.seat_player(PlayerSlot(2), "Client"));
    for (s, slot) in [(&early, 1), (&loaded, 2)] {
        let stats = s.player_stats(PlayerSlot(slot)).unwrap();
        assert_eq!((stats.kills, stats.score, stats.deaths), (1, 100, 2));
        assert_eq!(s.seat_lives(PlayerSlot(slot)), (1, false));
        assert_eq!(s.player_stats(PlayerSlot(0)).unwrap().score, 40);
    }
}

/// T09-855: a script that brings the team to the chapter stands each at his own offset.
#[test]
fn a_script_that_brings_the_team_to_the_chapter_spreads_it() {
    use crate::coop::PlayerSlot;
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut s = PlaySession::new(room, physics);
    let at = s.scene().start().position + Vec3::new(0.0, 0.0, 3.0);
    let report = s.gameplay.spawn_records(&[
        Record::new(1, "CWorldInfoEntity").member(
            "CWorldInfoEntity",
            "2",
            RecordValue::Ref(Some(10)),
        ),
        record(10, "CChapterInfoEntity", at),
    ]);
    let world = report.entities[0].1.expect("spawned");
    assert!(s.seat_player(PlayerSlot(1), "Client"));
    s.step_seats(&[], DT);
    s.gameplay.action_for_test(
        crate::macros::MacroValue::Entity(world),
        "TeleportPlayersToCurentChapter",
        &[],
    );
    s.step_seats(&[], DT);
    let feet = |s: &PlaySession, i| s.player_info(PlayerSlot(i)).unwrap().feet;
    let apart = feet(&s, 1) - feet(&s, 0);
    assert!(Vec3::new(apart.x, 0.0, apart.z).length() > 0.9, "{apart}");
}

/// T09-855: after a load and a restart, one who is not back yet keeps the lives of the save and
/// has the board of the chapter's start.
#[test]
fn a_restart_before_a_teammate_is_back_keeps_his_lives() {
    use crate::coop::PlayerSlot;
    let (mut s, second, _) = level();
    let (mut loaded, _, _) = level();
    assert!(s.seat_player(PlayerSlot(1), "Client"));
    s.update(&PlayInput::default(), DT);
    s.credit_seat(1, 30);
    assert!(s.gameplay.activate_chapter(second));
    s.update(&PlayInput::default(), DT);
    s.credit_seat(1, 100);
    s.as_seat(PlayerSlot(1), |s| s.game_mode.set_lives_state(1, false));
    loaded
        .load_state(&s.save_state().expect("encodes"))
        .expect("loads");
    assert!(loaded.restart_chapter());
    assert!(loaded.seat_player(PlayerSlot(1), "Client"));
    let stats = loaded.player_stats(PlayerSlot(1)).unwrap();
    assert_eq!((stats.kills, stats.score), (1, 30));
    assert_eq!(loaded.seat_lives(PlayerSlot(1)), (1, false));
}

/// T12-027: a loaded game still says where the level file put each thing, under the same ids.
#[test]
fn a_loaded_game_knows_the_level_as_it_was_made() {
    let (mut s, _, enemy) = level();
    assert!(s.level_world().is_none(), "nothing has run yet");
    s.update(&PlayInput::default(), DT);
    kill(&mut s, enemy);
    s.update(&PlayInput::default(), DT);
    let (mut loaded, _, _) = level();
    loaded
        .load_state(&s.save_state().expect("encodes"))
        .expect("loads");
    assert!(loaded.gameplay.puppet(enemy).is_none());
    let made = loaded.level_world().expect("kept as the game was loaded");
    assert!(made.puppet(enemy).is_some());
}

/// T09-855: a game saved while the player waited for his first action after a team's restart is
/// not unhurtable for ever when loaded.
#[test]
fn a_loaded_game_s_wait_for_the_first_action_runs_out() {
    let (mut s, _, _) = level();
    s.update(&PlayInput::default(), DT);
    s.protect_boot();
    let (mut loaded, _, _) = level();
    loaded
        .load_state(&s.save_state().expect("encodes"))
        .unwrap();
    for _ in 0..240 {
        loaded.update(&PlayInput::default(), DT);
    }
    let health = loaded.health();
    loaded.hurt_by_world(10.0);
    assert!(loaded.health() < health);
}

/// T06-032: a level with no chapter chain has nothing to go back to: a death puts the player at the level's start and the
/// world goes on, its scripts and its music with it (only a reset to a chapter starts the music over, `boot_music`).
#[test]
fn a_death_in_a_level_without_chapters_does_not_start_its_music_over() {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut s = PlaySession::new(room, physics);
    s.update(&PlayInput::default(), DT);
    assert!(!s.checkpoint_wants_carry(), "there is no chapter");
    // The music has begun; what counts the starts of each slot must not move (a start over would count one).
    let starts = |s: &PlaySession| {
        let view = s.gameplay.music_view();
        (view.current, view.slots.map(|slot| slot.generation))
    };
    let before = starts(&s);
    assert!(before.0.is_some(), "the level's music has begun");
    kill_player(&mut s);
    assert_eq!(s.deaths(), 1);
    assert!(!s.take_restored(), "no world was put back");
    assert_eq!(starts(&s), before);
}
