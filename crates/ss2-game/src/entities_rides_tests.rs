use ss2_core::math::Vec3;
use ss2_physics::query::QueryWorld;
use ss2_sim::{Record, RecordValue, Transform};

use super::*;
use crate::entities::player_entity_id;
use crate::rides::{RideCamera, RideKind, Seat};

const RIDE: &str = "Content/Test/Ride.ep";
const DT: f32 = 0.05;

fn profile(flags: u32) -> RideProfile {
    RideProfile {
        seats: vec![Seat {
            name: "Seat".into(),
            flags,
            at: Vec3::Y,
            enter: Some(Vec3::new(-2.0, 0.0, 0.0)),
            ..Seat::default()
        }],
        kind: RideKind::Other,
        camera: RideCamera::named(""),
        camera_origin: 0.0,
        gun: None,
        secondary: None,
        icon: None,
        ammo_icon: None,
        gun_pivot: None,
    }
}

fn ride_record(id: u32) -> Record {
    Record {
        placement: Some(Transform::from_translation([0.0, 0.0, -3.0])),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member(
        "SPuppetEntity",
        "en_pppPuppetParams",
        RecordValue::File(RIDE.into()),
    )
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(500))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(500))
    .member(
        "SPuppetProperties",
        "ep_pcbCharacterBehavior",
        RecordValue::Ref(None),
    )
}

fn world_with(flags: u32, record: Record) -> (GameplayWorld, EntityId) {
    let mut world = GameplayWorld::new();
    world.set_ride_profile(RIDE, profile(flags));
    let report = world.spawn_records(&[record]);
    world.set_event_log(true);
    world.sync_player(0, Vec3::ZERO, true, 100.0);
    (world, report.entities[0].1.expect("spawned"))
}

#[test]
fn a_boarded_ride_says_so_once_and_is_no_longer_in_the_way() {
    let (mut world, ride) = world_with(0, ride_record(1));
    let player = player_entity_id(0);
    let physics = QueryWorld::new();
    assert_eq!(world.colliders().len(), 1);
    assert_eq!(world.ride_to_board(Vec3::Y, Vec3::NEG_Z), Some((ride, 0)));
    assert!(world.board(player, ride, 0));
    assert!(!world.board(player, ride, 0), "already riding");
    world.think_rides(&physics, DT);
    world.think_rides(&physics, DT);
    let counts = world.named_event_counts();
    for name in ["StartedRiding", "NewRider", "AllRidersSittingInRide"] {
        assert_eq!(counts.get(name), Some(&1), "{name}");
    }
    assert!(world.colliders().is_empty());
    assert!(world.damage_targets_mut().is_empty());
    assert_eq!(world.rider_on_seat(ride, "Seat"), Some(player));

    let at = world.leave_ride(player).expect("it was riding");
    assert!((at - Vec3::new(-2.0, 0.0, -3.0)).length() < 1e-4, "{at}");
    assert_eq!(world.named_event_counts().get("RiderLost"), Some(&1));
    assert_eq!(world.colliders().len(), 1);
}

#[test]
fn a_seat_closed_to_players_is_not_offered() {
    let (world, ride) = world_with(SEAT_NO_PLAYER, ride_record(1));
    assert_eq!(world.open_seat(ride), None);
    assert_eq!(world.ride_to_board(Vec3::Y, Vec3::NEG_Z), None);
}

#[test]
fn a_puppet_placed_with_a_rider_gets_it_and_a_script_throws_it_off() {
    let mut world = GameplayWorld::new();
    world.set_ride_profile(RIDE, profile(0));
    let list = Record::new(7, "CCharacterMounts").member(
        "CCharacterMounts",
        "cm_acmMounts",
        RecordValue::List(vec![RecordValue::Ref(Some(8))]),
    );
    let mount = Record::new(8, "CCharacterMount").member(
        "CCharacterMount",
        "cm_pppPuppetParams",
        RecordValue::File("Content/Test/NPCs/Rider.ep".into()),
    );
    world.set_mount_objects(&[(7, list), (8, mount)].into_iter().collect());
    let record = ride_record(1).member(
        "SPuppetEntity",
        "en_hcpInstanceMounts",
        RecordValue::Ref(Some(7)),
    );
    let ride = world.spawn_records(&[record]).entities[0].1.unwrap();
    world.set_event_log(true);
    world.think_rides(&QueryWorld::new(), DT);
    let rider = world.rider_on_seat(ride, "Seat").expect("mounted");
    assert_eq!(world.ride_of(rider), Some((ride, 0)));
    assert_eq!(world.open_seat(ride), None, "taken");
    assert_eq!(
        world.named_event_counts().get("AllRidersSittingInRide"),
        Some(&1)
    );
    assert_eq!(
        world.ride_call(
            &MacroValue::Entity(ride),
            "GetRiderOnSeat",
            &[MacroValue::Str("Seat".into())]
        ),
        Some(MacroValue::Entity(rider))
    );
    assert!(
        world
            .ride_action(&[ride], "ExitAllRidersFromRide", &[])
            .is_some()
    );
    assert_eq!(world.open_seat(ride), Some(0));
}
