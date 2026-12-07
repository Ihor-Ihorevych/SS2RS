use std::sync::Arc;

use ss2_core::math::Vec3;
use ss2_sim::{Record, RecordValue, Transform};
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use super::super::{PlayInput, PlaySession};
use crate::damage::{Damage, Dealer};
use crate::projectile::DamageType;
use crate::rides::{Mobility, RideCamera, RideKind, RideProfile, Seat};

const RIDE: &str = "Content/Test/Hover.ep";
const DT: f32 = 1.0 / 60.0;

/// The test room with a hovercraft 3 m ahead of the player.
fn session() -> (PlaySession, ss2_sim::EntityId) {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut s = PlaySession::new(room, physics);
    s.gameplay.set_ride_profile(
        RIDE,
        RideProfile {
            seats: vec![Seat {
                name: "Seat".into(),
                flags: 0,
                at: Vec3::Y,
                enter: None,
            }],
            kind: RideKind::Ground(Mobility {
                forward: 10.0,
                backward: 6.0,
                side: 6.0,
                accel: 30.0,
                decel: 15.0,
                jump: 5.0,
            }),
            camera: RideCamera::named("HoverFighterCamera"),
            camera_origin: 1.2,
            gun: None,
        },
    );
    let at = s.feet() + Vec3::new(0.0, 0.0, -3.0);
    let record = Record {
        placement: Some(Transform::from_translation(at.to_array())),
        ..Record::new(1, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(1))
    .member(
        "SPuppetEntity",
        "en_pppPuppetParams",
        RecordValue::File(RIDE.into()),
    )
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(50))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(50))
    .member(
        "SPuppetProperties",
        "ep_pcbCharacterBehavior",
        RecordValue::Ref(None),
    );
    let ride = s.gameplay.spawn_records(&[record]).entities[0].1.unwrap();
    (s, ride)
}

fn press_use(s: &mut PlaySession) {
    let input = PlayInput {
        use_object: true,
        ..PlayInput::default()
    };
    s.update(&input, DT);
}

#[test]
fn the_use_key_gets_in_the_keys_drive_and_the_use_key_gets_out() {
    let (mut s, ride) = session();
    press_use(&mut s);
    assert_eq!(s.riding(), Some(ride));
    let from = s.gameplay.puppet(ride).unwrap().position;
    let forward = PlayInput {
        movement: Vec3::Z,
        ..PlayInput::default()
    };
    for _ in 0..30 {
        s.update(&forward, DT);
    }
    let to = s.gameplay.puppet(ride).unwrap().position;
    assert!(from.z - to.z > 2.0, "{from} {to}");
    assert!((s.feet() - to).length() < 0.1, "the player goes with it");
    // The picture is taken from behind the seat.
    assert!(s.ride_view().position.z > s.camera().position.z + 1.0);
    press_use(&mut s);
    assert_eq!(s.riding(), None);
    assert!((s.feet() - to).length() < 4.0);
}

#[test]
fn the_ride_takes_the_hits_and_throws_the_player_out_when_it_is_destroyed() {
    let (mut s, ride) = session();
    press_use(&mut s);
    let health = s.health();
    let hit = Damage {
        amount: 30.0,
        damage_type: DamageType::Piercing,
        dealer: Dealer::World,
        direction: Vec3::Z,
        point: s.feet(),
    };
    s.apply_damage_to_player(hit);
    assert_eq!(s.health(), health);
    assert_eq!(s.gameplay.puppet(ride).unwrap().health, 20.0);
    s.apply_damage_to_player(hit);
    assert_eq!(s.riding(), None);
    assert_eq!(s.health(), health);
}

#[test]
fn a_script_can_seat_the_player_and_throw_it_out() {
    let (mut s, ride) = session();
    s.update(&PlayInput::default(), DT);
    let player = crate::entities::player_entity_id(0);
    assert!(s.gameplay.board(player, ride, 0));
    s.update(&PlayInput::default(), DT);
    assert!(s.drive.is_some());
    s.gameplay.leave_ride(player);
    s.update(&PlayInput::default(), DT);
    assert!(s.drive.is_none());
    let beside = s.gameplay.exit_point(ride, 0).unwrap();
    assert!((s.feet() - beside).length() < 0.5, "{}", s.feet());
}
