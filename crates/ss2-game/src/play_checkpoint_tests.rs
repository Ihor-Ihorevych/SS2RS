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

#[test]
fn falling_out_of_the_level_is_an_abyss_death_that_takes_a_life() {
    let (mut s, _, enemy) = level();
    s.update(&PlayInput::default(), DT);
    let lives = s.game_mode().lives_left();
    kill(&mut s, enemy);
    s.teleport(Vec3::new(0.0, -1.0e6, 0.0));
    s.update(&PlayInput::default(), DT);
    // T09-573: the fall is an abyss death, which takes a life.
    assert_eq!((s.respawns(), s.deaths()), (1, 1));
    assert_eq!(s.game_mode().lives_left().map(|l| l + 1), lives);
    assert!(s.gameplay.puppet(enemy).is_some());
    assert!((s.feet() - s.scene().start().position).length() < 0.1);
}
