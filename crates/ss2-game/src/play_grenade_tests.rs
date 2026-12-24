use std::sync::Arc;

use ss2_vfs::MemoryVfs;
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use super::*;
use crate::play::PlayInput;
use crate::weapon_data::ammo_cap;

const DT: f32 = 1.0 / 60.0;

/// A session on the test room with the retail numbers already read, and `count` grenades.
fn armed(count: u32) -> (PlaySession, Inventory) {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut session = PlaySession::new(room, physics);
    session.grenade.data = Some(crate::hand_grenade::tests::retail());
    let mut ammo = Inventory::new();
    ammo.set_cap(AmmoKind::HandGrenades, ammo_cap(AmmoKind::HandGrenades));
    ammo.add(AmmoKind::HandGrenades, count);
    (session, ammo)
}

fn throw(session: &mut PlaySession, ammo: &mut Inventory) -> bool {
    session
        .throw_hand_grenade(ammo, &MemoryVfs::new())
        .unwrap()
        .is_some()
}

fn run(session: &mut PlaySession, seconds: f32) {
    for _ in 0..(seconds / DT).round() as usize {
        session.update(&PlayInput::default(), DT);
    }
}

#[test]
fn one_press_throws_one_and_the_next_waits_a_second() {
    let (mut s, mut ammo) = armed(3);
    assert!(throw(&mut s, &mut ammo));
    assert_eq!(ammo.count(AmmoKind::HandGrenades), 2);
    run(&mut s, 0.5);
    assert!(!throw(&mut s, &mut ammo), "too soon");
    run(&mut s, 0.5);
    assert!(throw(&mut s, &mut ammo));
    assert_eq!(ammo.count(AmmoKind::HandGrenades), 1);
}

#[test]
fn with_none_left_nothing_leaves() {
    let (mut s, mut ammo) = armed(0);
    assert!(!throw(&mut s, &mut ammo));
    assert!(s.projectiles().is_empty());
}

#[test]
fn a_grenade_at_the_feet_bounces_then_bursts_and_hurts_the_thrower_a_fifth() {
    let (mut s, mut ammo) = armed(1);
    s.set_vitals(100.0, 0.0);
    let eye = s.camera().position;
    s.look_at(eye + Vec3::new(0.0, -1.0, -0.05));
    assert!(throw(&mut s, &mut ammo));
    // Inside `bp_fDontExplodePeriod` it only bounces.
    run(&mut s, 0.9);
    assert_eq!(s.projectiles().len(), 1);
    let at = s.projectiles().positions().next().unwrap();
    assert!(at.y > -0.1, "above the floor: {at}");
    run(&mut s, 4.2);
    assert!(s.projectiles().is_empty(), "the fuse is 5 s at the most");
    let lost = 100.0 - s.health();
    assert!(lost > 0.0 && lost <= 120.0 * 0.2 + 0.5, "{lost}");
}

/// T09-855: a reset to the chapter ends the wait of a throw in every seat.
#[test]
fn a_reset_to_the_chapter_ends_the_wait_between_two_grenades() {
    use crate::coop::PlayerSlot;
    let (mut s, mut ammo) = armed(8);
    assert!(s.seat_player(PlayerSlot(1), "Client"));
    s.as_seat(PlayerSlot(1), |s| {
        s.grenade.data = Some(crate::hand_grenade::tests::retail());
        assert!(throw(s, &mut ammo));
    });
    assert!(throw(&mut s, &mut ammo));
    assert!(!throw(&mut s, &mut ammo), "one at a time");
    s.continue_after_game_over();
    assert!(throw(&mut s, &mut ammo), "the one who asked");
    let theirs = s.as_seat(PlayerSlot(1), |s| throw(s, &mut ammo));
    assert_eq!(theirs, Some(true), "his teammate");
}

/// T09-855: a teammate with a prop in his hands does not stop the others throwing.
#[test]
fn what_a_teammate_carries_does_not_stop_a_grenade() {
    use ss2_sim::{Record, RecordValue, Transform};
    let (mut s, mut ammo) = armed(1);
    assert!(s.seat_player(crate::coop::PlayerSlot(1), "Two"));
    let record = Record {
        placement: Some(Transform::from_translation([30.0, 1.0, 30.0])),
        ..Record::new(9, "SPropEntity")
    }
    .member(
        "SPropEntity",
        "200",
        RecordValue::File("Models/Box.mdl".into()),
    );
    let prop = s.gameplay.spawn_records(&[record]).entities[0].1.unwrap();
    s.gameplay.set_carrier_slot(1);
    assert!(s.gameplay.take_prop(prop));
    assert!(throw(&mut s, &mut ammo));
}
