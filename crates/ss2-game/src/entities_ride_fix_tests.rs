use ss2_core::math::{Quat, Vec3};
use ss2_physics::query::QueryWorld;
use ss2_sim::{Record, RecordValue, Transform};

use super::*;
use crate::rides::{RideCamera, RideKind, RideProfile, Seat};

const RIDE: &str = "Content/Test/Ride.ep";
const DT: f32 = 0.05;

fn tilted_ride(rotation: Quat) -> (GameplayWorld, EntityId) {
    let mut world = GameplayWorld::new();
    world.set_ride_profile(
        RIDE,
        RideProfile {
            seats: vec![Seat {
                name: "Seat".into(),
                at: Vec3::Y,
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
            gun_limits: None,
            shooting: false,
        },
    );
    let record = Record {
        placement: Some(Transform::new(rotation.to_array(), [0.0, 0.0, -3.0])),
        ..Record::new(1, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(1))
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
    );
    let report = world.spawn_records(&[record]);
    (world, report.entities[0].1.expect("spawned"))
}

/// `IsRideFixed`: the pitch and the bank, each up to 80 degrees.
#[test]
fn a_ride_is_fixed_up_to_eighty_degrees_of_pitch_and_bank() {
    let pitch = |d: f32| Quat::from_rotation_x(d.to_radians());
    let bank = |d: f32| Quat::from_rotation_z(d.to_radians());
    assert!(is_fixed(Quat::IDENTITY));
    assert!(is_fixed(pitch(79.0)) && is_fixed(pitch(-79.0)));
    assert!(!is_fixed(pitch(81.0)) && !is_fixed(pitch(-81.0)));
    assert!(is_fixed(bank(10.0)) && is_fixed(bank(79.0)));
    assert!(!is_fixed(bank(-85.0)));
    // Turning about the vertical changes nothing.
    assert!(is_fixed(Quat::from_rotation_y(2.0) * pitch(60.0)));
}

/// The ride on its side is not fixed; it is righted by the use key at 60 degrees a second, over
/// when the doubled tilt is within the limit, and then it stands upright.
#[test]
fn a_tilted_ride_rights_itself_at_sixty_degrees_a_second() {
    let heading = Quat::from_rotation_y(1.0);
    let (mut world, ride) = tilted_ride(heading * Quat::from_rotation_z(100f32.to_radians()));
    let physics = QueryWorld::new();
    assert!(!world.ride_is_fixed(ride));
    assert!(!world.ride_is_fixing(ride));
    // The fixer stands behind it: there is nothing across its heading to lean to.
    let behind = Vec3::new(0.0, 0.0, -3.0) - heading * Vec3::NEG_Z * 3.0;
    assert!(world.fix_ride(ride, behind));
    assert!(!world.fix_ride(ride, behind), "already at it");
    // Half a second of it: 30 degrees less.
    for _ in 0..10 {
        world.think_rides(&physics, DT);
    }
    let tilt = |w: &GameplayWorld| {
        let (_, rotation, _) = w
            .puppet(ride)
            .unwrap()
            .model_transform
            .to_scale_rotation_translation();
        tilt_of(rotation).1.to_degrees()
    };
    assert!((tilt(&world) - 70.0).abs() < 1.5, "{}", tilt(&world));
    assert!(world.ride_is_fixed(ride) && world.ride_is_fixing(ride));
    // Within 40 degrees (a second in) it is done and upright, as it was headed.
    for _ in 0..20 {
        world.think_rides(&physics, DT);
    }
    assert!(!world.ride_is_fixing(ride));
    let (_, rotation, _) = world
        .puppet(ride)
        .unwrap()
        .model_transform
        .to_scale_rotation_translation();
    assert!(tilt_of(rotation).1 < 1e-3);
    assert!((crate::turret::yaw_of(rotation) - 1.0).abs() < 1e-3);
}

#[test]
fn a_ride_that_is_fixed_has_nothing_to_fix() {
    let (mut world, ride) = tilted_ride(Quat::from_rotation_x(30f32.to_radians()));
    assert!(world.ride_is_fixed(ride));
    assert!(!world.fix_ride(ride, Vec3::ZERO));
}

/// T09-817: the target leans towards the player who rights the ride, by atan 0.5 when he stands
/// at its side.
#[test]
fn a_righted_ride_is_turned_towards_its_fixer() {
    let at = Vec3::new(0.0, 0.0, -3.0);
    let target = righting_target(Quat::from_rotation_z(2.0), at, at + Vec3::X * 4.0);
    let up = target * Vec3::Y;
    assert!((up.x - 0.5 / 1.25f32.sqrt()).abs() < 1e-3, "{up}");
    assert!((target * Vec3::NEG_Z - Vec3::NEG_Z).length() < 1e-3);
}
