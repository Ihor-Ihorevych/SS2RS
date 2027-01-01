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
        .throw_hand_grenade(ammo, false, &MemoryVfs::new())
        .unwrap()
        .is_some()
}

/// T09-820: with serious damage on, a deathmatch grenade carries the deathmatch's 2.5 and the others the 4.
#[test]
fn a_serious_damage_grenade_hurts_by_the_multiplier_of_the_kind_of_game() {
    use crate::items::PowerUpIndex;
    for (deathmatch, powered, want) in [
        (false, true, 4.0),
        (true, true, 2.5),
        (true, false, 1.0),
        (false, false, 1.0),
    ] {
        let (mut s, mut ammo) = armed(1);
        if powered {
            s.power_ups
                .receive(PowerUpIndex::Damage, s.play_time, false);
        }
        let id = s
            .throw_hand_grenade(&mut ammo, deathmatch, &MemoryVfs::new())
            .unwrap()
            .expect("thrown");
        assert_eq!(s.projectiles().damage_multiplier_of(id), Some(want));
    }
}

/// T09-820: a deathmatch reads the throw from the deathmatch player file, the others from the single-player one.
#[test]
fn a_deathmatch_reads_its_own_player_file_for_the_throw() {
    let (mut s, mut ammo) = armed(1);
    s.grenade.data = None;
    let err = |deathmatch| {
        crate::hand_grenade::HandGrenade::load_for(&MemoryVfs::new(), deathmatch)
            .unwrap_err()
            .to_lowercase()
    };
    assert!(err(true).contains("playerpuppet_dm.ep"), "{}", err(true));
    assert!(!err(false).contains("_dm"), "{}", err(false));
    // And the throw itself asks for it.
    let said = s
        .throw_hand_grenade(&mut ammo, true, &MemoryVfs::new())
        .unwrap_err();
    assert!(said.contains("playerpuppet_dm.ep"), "{said}");
    let said = s
        .throw_hand_grenade(&mut ammo, false, &MemoryVfs::new())
        .unwrap_err();
    assert!(!said.contains("_dm"), "{said}");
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
fn a_grenade_at_the_feet_bursts_on_the_thrower_and_hurts_him_a_fifth() {
    let (mut s, mut ammo) = armed(1);
    s.set_vitals(100.0, 0.0);
    let eye = s.camera().position;
    s.look_at(eye + Vec3::new(0.0, -1.0, -0.05));
    assert!(throw(&mut s, &mut ammo));
    // It bounces off the floor and ignores him for its first half second.
    run(&mut s, 0.4);
    assert_eq!(s.projectiles().len(), 1);
    let at = s.projectiles().positions().next().unwrap();
    assert!(at.y > -0.1, "above the floor: {at}");
    // Then it touches him (T09-944), which no `bp_fDontExplodePeriod` holds back.
    run(&mut s, 0.5);
    assert!(s.projectiles().is_empty());
    let lost = 100.0 - s.health();
    assert!(lost > 0.0 && lost <= (20.0 + 120.0) * 0.2 + 0.5, "{lost}");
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

/// T08-160: nobody throws one into a scripted scene, whoever asks: a guest's key comes to the host with his input.
#[test]
fn no_grenade_is_thrown_while_a_scene_plays() {
    use ss2_sim::{Record, RecordValue};
    let (mut s, mut ammo) = armed(3);
    let camera = Record::new(900, "SCameraEntity")
        .member("CEntityProperties", "4", RecordValue::Text("Cam900".into()))
        .member("CEntity", "1", RecordValue::Int(900))
        .member(
            "SCameraProperties",
            "1",
            RecordValue::Text("Default".into()),
        );
    let cam = s.gameplay.spawn_records(&[camera]).entities[0].1.unwrap();
    s.gameplay.set_camera_animations(
        cam,
        vec![ss2_format_ans::Animation {
            name: "Default".into(),
            first_frame: 0,
            last_frame: 300,
            seconds_per_frame: 1.0 / 30.0,
            fps: 30.0,
            translations: Vec::new(),
            rotations: Vec::new(),
            scalars: Vec::new(),
            events: Vec::new(),
        }],
    );
    assert!(s.gameplay.play_camera(cam, "Default"));
    run(&mut s, 0.5);
    assert!(s.gameplay.current_camera().is_some(), "the scene plays");
    assert!(!throw(&mut s, &mut ammo));
    assert_eq!(ammo.count(AmmoKind::HandGrenades), 3, "and none is spent");
    s.gameplay.camera_user_break(cam);
    run(&mut s, 0.5);
    assert!(s.gameplay.current_camera().is_none());
    assert!(throw(&mut s, &mut ammo), "after it he can");
}
